#!/usr/bin/env bash
# Run from the KMiri checkout. Only the temporary rustc source copy is patched.
set -euo pipefail
patch_dir=$(cd "$(dirname "$0")" && pwd)
RUSTUP_TOOLCHAIN=$(rustup show active-toolchain | cut -d' ' -f1)
export RUSTUP_TOOLCHAIN
sysroot=$(rustc --print sysroot)
src=$sysroot/lib/rustlib/rustc-src/rust/compiler/rustc_const_eval
if ! rustc -Vv | grep -Fx 'commit-hash: 5f4effd579500175af844241eb179e756190f1e7' >/dev/null; then
    echo 'This patch targets nightly-2026-11-16.' >&2
    exit 1
fi
mkdir -p "$HOME/tmp/agents"
work=$(mktemp -d "$HOME/tmp/agents/kmiri-frame.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export TMPDIR=$work
cd "$work"
cp -r "$src/src" .
git apply -p3 "$patch_dir/frame.patch"
args=(--edition 2024 -Dwarnings -Zcrate-attr='feature(rustc_private)')
while read -r dep; do
    args+=(--extern "$dep")
done < <(sed -n '/^\[dependencies\]/,$s/^\([a-z0-9_]*\) = .*/\1/p' "$src/Cargo.toml")
rustc "${args[@]}" --crate-type lib --emit metadata src/lib.rs
# Attach a probe inside the copied module so it can build a two-frame fixture.
cat >>src/lib.rs <<'RS'
extern crate rustc_driver;
extern crate rustc_interface;
struct Check;
impl rustc_driver::Callbacks for Check {
    fn after_analysis<'tcx>(
        &mut self,
        _: &rustc_interface::interface::Compiler,
        tcx: ty::TyCtxt<'tcx>,
    ) -> rustc_driver::Compilation {
        interpret::check_snapshot(tcx);
        rustc_driver::Compilation::Stop
    }
}
fn main() {
    rustc_driver::compiler_entrypoint(&std::env::args().collect::<Vec<_>>(), &mut Check);
}
RS
echo 'pub(crate) use self::stack::check_snapshot;' >> src/interpret/mod.rs
cat >>src/interpret/place.rs <<'RS'
pub(super) fn test_wide_place<'tcx>(
    layout: TyAndLayout<'tcx>,
    ptr: Pointer<CtfeProvenance>,
    meta: Scalar,
) -> MPlaceTy<'tcx> {
    MPlaceTy {
        mplace: MemPlace {
            ptr: ptr.into(),
            meta: MemPlaceMeta::Meta(meta),
            misaligned: None,
        },
        layout,
    }
}
pub(super) fn test_place<'tcx>(layout: TyAndLayout<'tcx>, locals_addr: usize) -> PlaceTy<'tcx> {
    PlaceTy {
        layout,
        place: Place::Local {
            local: mir::RETURN_PLACE,
            offset: None,
            locals_addr,
        },
    }
}
RS
cat >>src/interpret/stack.rs <<'RS'
pub(crate) fn check_snapshot(tcx: TyCtxt<'_>) {
    let (id, _) = tcx.entry_fn(()).unwrap();
    let body = tcx.optimized_mir(id);
    let layout = tcx
        .layout_of(ty::TypingEnv::fully_monomorphized().as_query_input(tcx.types.unit))
        .unwrap();
    let old = CtfeProvenance::from(AllocId(1.try_into().unwrap()));
    let new = CtfeProvenance::from(AllocId(2.try_into().unwrap()));
    let ptr = Scalar::from_pointer(Pointer::new(old, rustc_abi::Size::from_bytes(8)), &tcx);
    let leaf = LocalState {
        layout: Cell::new(None),
        value: LocalValue::Live(Operand::Immediate(Immediate::ScalarPair(ptr, ptr))),
    };
    let mut root = Frame {
        body,
        instance: ty::Instance::mono(tcx, id),
        extra: 10,
        return_cont: ReturnContinuation::Stop { cleanup: true },
        return_place: MPlaceTy::fake_alloc_zst(layout).into(),
        locals: IndexVec::from_elem(leaf, &body.local_decls),
        va_list: vec![],
        track_caller_arg: None,
        tracing_span: SpanGuard::new(),
        loc: Left(mir::Location::START),
    };
    let mut v =
        Frame::try_snapshot_stack(std::slice::from_ref(&root), Ok::<_, ()>, |x| Ok(*x)).unwrap();
    let caller = v.pop().unwrap();
    root.return_place = super::place::test_place(layout, caller.locals_addr());
    root.return_cont = ReturnContinuation::Goto {
        ret: Some(mir::START_BLOCK),
        unwind: mir::UnwindAction::Continue,
    };
    let wide = super::place::test_wide_place(layout, Pointer::new(old, rustc_abi::Size::ZERO), ptr);
    let mut caller = caller;
    caller.locals[mir::RETURN_PLACE].value = LocalValue::Live(Operand::Indirect(*wide.mplace()));
    caller.va_list.push(wide);
    let src = [caller, root];
    let cloned = Frame::try_snapshot_stack(
        &src,
        |p| {
            assert_eq!(p, old);
            Ok::<_, ()>(new)
        },
        |x| Ok(*x + 1),
    )
    .unwrap();
    assert_ne!(cloned[0].locals_addr(), src[0].locals_addr());
    for (stack, prov, extra) in [(&src[..], old, 10), (&cloned[..], new, 11)] {
        assert_eq!(stack[1].extra, extra);
        let LocalValue::Live(Operand::Indirect(place)) = stack[0].locals[mir::RETURN_PLACE].value
        else {
            panic!()
        };
        assert_eq!(place.ptr.into_raw_parts().0, Some(prov));
        let MemPlaceMeta::Meta(Scalar::Ptr(meta, _)) = place.meta else {
            panic!()
        };
        assert_eq!(meta.into_raw_parts().0, prov);
        assert_eq!(*stack[0].va_list[0].mplace(), place);
        assert_eq!(
            stack[1]
                .return_place
                .as_mplace_or_local()
                .right()
                .unwrap()
                .2,
            stack[0].locals_addr()
        );
        let LocalValue::Live(Operand::Immediate(Immediate::ScalarPair(
            Scalar::Ptr(a, _),
            Scalar::Ptr(b, _),
        ))) = stack[1].locals[mir::RETURN_PLACE].value
        else {
            panic!()
        };
        assert_eq!(a, b);
        assert_eq!(a.into_raw_parts(), (prov, rustc_abi::Size::from_bytes(8)));
    }
    assert!(Frame::try_snapshot_stack(&src, |_| Err(()), |x| Ok(*x)).is_err());
    println!(
        "snapshot OK: caller, locals, aliases, provenance, metadata, varargs, frame extras, failed mapping"
    );
}
RS
echo 'fn main() {}' >input.rs
rustc "${args[@]}" --crate-type bin -o probe -L "native=$sysroot/lib" src/lib.rs
LD_LIBRARY_PATH="$sysroot/lib:${LD_LIBRARY_PATH:-}" ./probe --sysroot "$sysroot" input.rs
