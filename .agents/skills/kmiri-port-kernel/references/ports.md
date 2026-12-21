# 已有移植与运行入口

从聚合仓库根目录查找文件。按目标选择一行，再读该项目的运行脚本和对应调用点。样本的编译选项、内存地址和检查开关只适用于它自己的构建。

| 新内核的特征 | 优先参考 | 关键文件和适用范围 |
| --- | --- | --- |
| x86-64，有页表、任务和完整启动链 | DragonOS | `DragonOS/tools/kmiri/` 的 README、`package.sh`、`kmiri_main.rs`、`run.sh` 和 `kmiri.toml` 将内核包装为独立可解释的 bin。看 `DragonOS/kernel/src/arch/mod.rs` 如何保留 x86_64 模块名，再看同目录 `kmiri/` 下的 `insn.rs`、`init/boot.rs`、`kmiri.rs`、`user.rs`。从 BSP 经原生 init 路径进入脚本，磁盘和多核另有配置。 |
| x86-64，分层页分配器、CPU-local、内核测试框架 | Asterinas | `asterinas/ostd/src/lib.rs` 切到 `asterinas/ostd/src/arch/miri/`，复用 x86 模块。查 `asterinas/ostd/src/mm/frame/allocator.rs`、`asterinas/ostd/src/mm/heap/mod.rs` 和 `asterinas/ostd/src/cpu/local/mod.rs`。聚合仓库的 `tests/init/` 是 OSDK 测试内核，`tests/asterinas.toml` 是共用机器，专用案例以 `kmiri/Makefile` 选用的配置为准。 |
| RISC-V 裸机，固定板级布局、CSR、PMP、进程/应用 | Tock | `tock/arch/kmiri/src/` 的 `machine.rs`、`pmp.rs`、`script.rs`，以及 `tock/boards/configurations/qemu_rv64_virt/qemu_rv64_virt-kmiri/` 的入口、布局、机器与脚本。RV32 用同构的 RV32 目录。看 `tock/kernel/src/process_standard.rs` 如何调用 `object_notify`。 |
| 无 MMU 的 RTOS，自定义 target、非 Cargo 构建、原地 realloc | BlueOS | 先看 `blueos/README.md`、`blueos/run.sh`、`blueos/kmiri.toml`，再看 `blueos/kernel/kernel/kernel/src/` 下的 `arch/kmiri/`、`boards/kmiri/`、`allocator/notify.rs`。GN/Ninja 生成解释命令，使用目标专用 sysroot。区分此路径和早期 `vivo-blueos/`。 |
| 只验证 Rust 模块，依赖 C 或外部实现 | Linux / Redox | `linux/makefile.local`、`linux/rust/Makefile`、`book/src/appendix/rust-for-linux.md` 区分单元测试、doctest、Rust 替身与 UML passthrough。标清 C 代码的检查边界。`Redox/kmiri.toml` 只给布局等配置，`Redox/rmm/src/main.rs` 使用 EmulateArch，不能凭两者推断整核已接入。 |

## 定向验证示例

在实际执行目录检查 `rustup show active-toolchain`、`rustc -Vv`、`command -v cargo-miri` 和 `cargo miri --version`。子项目可能覆盖根目录 `rust-toolchain.toml`。确认工具来自本仓库的 fork；若需要安装，`(cd kmiri && ./miri install)` 会写入当前工具链。OSDK 仅用于星绽，安装见 `tool/install_miri_osdk.sh`。更改解释器后同步更新所用二进制，切换 target 或 std 补丁时区分 sysroot 和构建缓存。

以下命令是独立样例。只选与目标相关的一条，按相应 README 准备依赖。

```bash
# DragonOS 单核 initramfs，核对 init 脚本的系统调用与退出
(cd DragonOS && bash tools/kmiri/run.sh tools/kmiri/kmiri.toml)

# 星绽单个测试内核，观察新任务输出及 yield 返回
(cd tests/init && OSDK_LOCAL_DEV=1 \
  MIRIFLAGS="-Zkmiri-toml=$PWD/../asterinas.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" \
  cargo osdk miri test)

# Tock 无应用板，核对控制台输出以及最终等待中断的原因
(cd tock/boards/configurations/qemu_rv64_virt/qemu_rv64_virt-kmiri && \
  MIRI_SYSROOT="$(rustc --print sysroot)" \
  MIRIFLAGS="-Zkmiri-toml=$PWD/kmiri.toml -Zmiri-permissive-provenance" \
  cargo miri run --target riscv64imac-unknown-none-elf)

# BlueOS 已完成 setup 和 build 时，TEST_NAME 取实际完整测试名
(cd blueos && BLUEOS_MIRI_TEST_FILTER="--exact ${TEST_NAME:?}" ./run.sh test)

# 仅在修改对象释放模型时，示范如何选正反例
(cd kmiri && ./miri test kmiri/object-died-free-list)
(cd kmiri && ./miri test kmiri/object-double-free)
```

新 Cargo 入口用绝对路径把 `-Zkmiri-toml=$PWD/kmiri.toml` 放进 `MIRIFLAGS`，再用对应的 `cargo miri run --target … --bin …`。自定义 JSON target 的 setup 和 run 参照 DragonOS 脚本。检查脚本最终传参，特别是 DragonOS 和 BlueOS 默认关闭借用检查，星绽示例选择 Tree Borrows。不要把这些选项无条件复制到新内核。记录所有放宽项及影响，保留原始失败。BlueOS 的 `run_test` 退出码只看 UB 计数，同时核对实际选中项、OK 行和 `end: done`。需要交互定位时在解释器参数中加 `--debugger`，用 `/` 搜索函数或源码行。

## 移植审计

- 纳入主仓库维护的新 fork，按 `tool/port-audit.toml` 添加 `[kernel.<name>]`，核实 path、真实 upstream/branch、分叉基点 base、markers 和 groups。groups 和 `[[rule]]` 均按首次匹配，规则用窄路径及上下文，写明 id、why。分类为 switch、hook、test 或 cut。对 cut 优先消除行为差异，避免用整目录豁免掩盖问题。
- 已有基点时用 `python3 tool/port-audit.py --kernel <name>`，如 `--kernel tock`。未归类会失败，另查无条件改动。仅在确需联网重算 merge base 时使用 `--fetch`。
- 工具比较的是内核仓库 **base 到 HEAD**。另看 `git -C <kernel> diff HEAD` 和 `git -C <kernel> status --short -uall`，逐个读未跟踪文件和跨行 cfg。审计不能覆盖未提交内容或证明原生行为等价。没有可用上游基点时手工核查并标明范围，不为运行审计自行提交。
