# 已有移植与运行入口

从聚合仓库根目录查找文件。按目标选择一行，再读该项目的运行脚本和对应调用点。样本的编译选项、内存地址和检查开关只适用于它自己的构建。

| 新内核的特征 | 优先参考 | 关键文件和适用范围 |
| --- | --- | --- |
| 有页表、任务和完整启动链，从设备树找设备，没有“无类型页帧”的概念 | DragonOS | `DragonOS/tools/kmiri/` 的 README、`package.sh`、`kmiri_main.rs`、`run.sh` 和 `kmiri.toml` 将内核包装为独立可解释的 bin。`DragonOS/kernel/src/arch/mod.rs` 是切换点。移植层在同目录 `kmiri/`：`primitives.rs` 声明全部原语，页分配器、heap、vmalloc 和 virtio DMA 在实际边界直接调用内存原语，`init/` 负责引导和设备树，`interrupt/` 是中断入口、设备线和核间中断，`process/`、`user.rs`、`time.rs`、`mm/` 各管一块。从 0 号 CPU 经原生 init 路径进入用户程序，磁盘和多核另有配置。 |
| 有页表，分层页分配器，每 CPU 变量放在链接段里，自带内核测试框架 | Asterinas | 移植层在 `asterinas/ostd/src/arch/miri/`，另有 `asterinas/kernel/core/src/arch/miri/` 等几处（完整列表见 `tool/port-neutral.toml`）。内存原语在 `ostd/src/arch/miri/mod.rs` 声明，frame、heap、页表和 DMA 在实际边界直接调用。聚合仓库的 `tests/init/` 是 OSDK 测试内核，`tests/asterinas.toml` 是共用机器，专用案例以 `kmiri/Makefile` 选用的配置为准。 |
| 无页表，固定板级布局，单核，有用户进程和内存保护 | Tock | `tock/arch/kmiri/src/` 的 `machine.rs`（原语）、`interrupts.rs`、`syscall.rs`、`mpu.rs`，`tock/chips/kmiri_chip/`，`tock/boards/kmiri/`。可运行的两块板在 `tock/boards/configurations/kmiri/`：`kmiri-test-kernel` 跑内核自测，`kmiri-test-ci` 带应用。看 `tock/kernel/src/process_standard.rs` 和 `kernel/src/utilities/dma_slice.rs` 如何在实际边界直接调用原语。 |
| 无页表的多核 RTOS，自定义 target、非 Cargo 构建、原地 realloc，没有设备 | BlueOS | 先看 `blueos/README.md`、`blueos/run.sh`、`blueos/kmiri.toml`，再看 `blueos/kernel/kernel/kernel/src/` 下的 `arch/kmiri/`、`boards/kmiri/`、`allocator/mod.rs` 的 KMiri 分支。这是四个里最小的移植层。GN/Ninja 生成解释命令，使用目标专用 sysroot。区分此路径和早期 `vivo-blueos/`。 |
| 只验证 Rust 模块，依赖 C 或外部实现 | Linux / Redox | `linux/makefile.local`、`linux/rust/Makefile`、`book/src/appendix/rust-for-linux.md` 区分单元测试、doctest、Rust 替身与 UML passthrough。标清 C 代码的检查边界。`Redox/kmiri.toml` 只给布局等配置，`Redox/rmm/src/main.rs` 使用 EmulateArch，不能凭两者推断整核已接入。 |

编译目标沿用内核自己的（星绽、DragonOS 是 x86-64，Tock、BlueOS 是 RISC-V 64）。它只决定数据布局和系统调用号这类约定，KMiri 的原语和机器不随它变。

## 定向验证示例

在实际执行目录检查 `rustup show active-toolchain`、`rustc -Vv`、`command -v cargo-miri` 和 `cargo miri --version`。子项目可能覆盖根目录 `rust-toolchain.toml`，例如 Tock 会选中自己的工具链，那里面的普通 Miri 报 `unknown unstable option: kmiri-toml`。确认工具来自本仓库的 fork；若需要安装，`(cd kmiri && ./miri install)` 会写入当前工具链。OSDK 仅用于星绽，安装见 `tool/install_miri_osdk.sh`。更改解释器后同步更新所用二进制，切换 target 或 std 补丁时区分 sysroot 和构建缓存。

以下命令是独立样例。只选与目标相关的一条，按相应 README 准备依赖。

```bash
# DragonOS 单核 initramfs，核对各步系统调用的结果，正常以关机结束，退出码 0
(cd DragonOS && bash tools/kmiri/run.sh tools/kmiri/kmiri.toml)

# 星绽单个测试内核，观察新任务输出及 yield 返回
(cd tests/init && OSDK_LOCAL_DEV=1 \
  MIRIFLAGS="-Zkmiri-toml=$PWD/../asterinas.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows" \
  cargo osdk miri test)

# Tock 内核自测，先打印 "All tests finished."，再以 "all started CPUs are halted" 结束，退出码 1
(cd tock/boards/configurations/kmiri/kmiri-test-kernel && \
  export RUSTUP_TOOLCHAIN=nightly-2026-11-16 && \
  MIRI_SYSROOT="$(rustc --print sysroot)" \
  MIRIFLAGS="-Zkmiri-toml=$PWD/kmiri.toml -Zmiri-permissive-provenance" \
  cargo miri run --release --target riscv64imac-unknown-none-elf)

# BlueOS 已完成 setup 和 build 时，TEST_NAME 取实际完整测试名
(cd blueos && BLUEOS_MIRI_TEST_FILTER="--exact ${TEST_NAME:?}" ./run.sh test)

# 仅在修改对象释放模型时，示范如何选正反例
(cd kmiri && ./miri test kmiri/object-died-free-list)
(cd kmiri && ./miri test kmiri/object-double-free)
```

新 Cargo 入口用绝对路径把 `-Zkmiri-toml=$PWD/kmiri.toml` 放进 `MIRIFLAGS`，再用对应的 `cargo miri run --target … --bin …`。自定义 JSON target 的 setup 和 run 参照 DragonOS 脚本。检查脚本最终传参，特别是 DragonOS 和 BlueOS 默认关闭借用检查，星绽示例选择 Tree Borrows。不要把这些选项无条件复制到新内核。记录所有放宽项及影响，保留原始失败。BlueOS 的 `run_test` 退出码只看 UB 计数，同时核对实际选中项、OK 行和 `end: done`。需要交互定位时在解释器参数中加 `--debugger`，用 `/` 搜索函数或源码行。

## 移植检查

两个工具各查一半，都要求退出码 0。

**移植层里面**：`python3 tool/port-neutral.py --kernel <name>`。它在移植层里找真实处理器和平台的寄存器、指令、中断控制器、设备的名字，内联汇编，以及对原生架构文件的复用。

- 新内核在 `tool/port-neutral.toml` 加 `[kernel.<name>]`：`path`、`layer`（移植层的文件）、`outside`（名字带 miri、但不是移植层的文件）、`native`（原生架构的目录）。
- 上层内核强制要求的名字写进 `[[allow]]` 并给理由，尽量集中到一个文件。没有理由的例外、没匹配到任何地方的例外都算错。注释里可以说明原生怎么做，不算违规。

**移植层外面**：`python3 tool/port-audit.py --kernel <name>`。

- 纳入主仓库维护的新 fork，按 `tool/port-audit.toml` 添加 `[kernel.<name>]`，核实 path、真实 upstream/branch、分叉基点 base、markers 和 groups。groups 和 `[[rule]]` 均按首次匹配，规则用窄路径及上下文，写明 id、why。分类为 switch（切换点）、realarch（把选中真实架构的条件改成“且不是 KMiri”）、memory（实际内存边界的原语调用）、test、lint 或 cut（硬件裁剪或逻辑改动）。对 cut 优先消除行为差异，避免用整目录豁免掩盖问题。
- 没有条件编译、原生构建也会变的改动，每个文件写一条 `[[plain]]` 和理由。
- 未归类的改动会让工具失败。仅在确需联网重算 merge base 时使用 `--fetch`。
- 工具默认比较内核仓库 **base 到 HEAD**。需要验收暂存树时用 `--staged`，它比较 base 到当前 index tree。另看 `git -C <kernel> diff HEAD` 和 `git -C <kernel> status --short -uall`，逐个读未跟踪文件和跨行 cfg。审计不替代原生行为等价验证。没有可用上游基点时手工核查并标明范围，不为运行审计自行提交。
