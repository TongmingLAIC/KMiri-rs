# 移植时核对的实现约束

下文原语省略 `kern_miri_` 前缀。按所需机制查当前代码，避免直接从旧内核或历史文章复制声明。除配置文件外，以下解释器文件相对 `kmiri/src/`。

## 入口和地址布局

- 查 `eval.rs::entry_fn`。rustc 已选出的入口优先。裸机 `#![no_main]` 可用 `#[unsafe(no_mangle)] fn miri_start(argc: isize, argv: *const *const u8) -> isize`，是安全 Rust ABI。先查本 crate，再查依赖中的唯一导出。让它完成原生入口汇编必需的状态建立，转入同一个 Rust 初始化函数。保留 panic、退出与 idle 语义。
- 查 `shims/kmiri_sig.rs`。宽松签名检查只核对调用约定、非变参和参数数目等。逐一核对目标字宽、参数类型、指针、回调 ABI、输出缓冲区与返回值。多数原语是 `extern "Rust"`，`semihosting` 用 C ABI。
- 从同一配置的原生链接脚本和 ELF（如 `llvm-nm -n`）列出区间。对照 `mirch/config.rs`、`mirch/config_toml.rs`。显式选择 `page_table`，必填的 `total_mem_size` 是物理地址上限。高基址无 MMU 板需覆盖 RAM 末端并为解释器自顶向下的分配留空间。不要照抄另一块板的容量。显式 `[[memory_map]]` 的 base、len 按页对齐，非空、不重叠，usable 连续覆盖从 0 开始的解释器内核镜像，遗漏范围是空洞。核对默认引导区、ACPI、cmdline、initrd 与分配器可用范围。
- `[layout]` 解决固定符号取址，不能执行外部函数。仅取地址的汇编标签和实际会调用的函数要分开处理。对 linker 收集的同尺寸静态项用 `[[link_section]]` 的 name/start/end。见 `shims/extern_static.rs`，数组是只读副本，导出符号顺序未必等于链接顺序。CPU-local 副本看 `link_section_copy`，避免跨独立静态分配直接 memcpy。
- `[[kalloc]]` 提供固定地址的分配，可用 file 预装镜像，也可为驱动持有的寄存器块引用提供有效后备。实际设备仍要按窗口单独配置。机器描述中相对文件路径按相应字段的解析规则核实。

## 分配器与页表

查 `mirch/physical_mem.rs`、`alloc_addresses/kernel_object.rs`，以地址类型和所有权交接选择通知。

| 原生事件 | 接入方式 |
| --- | --- |
| 有页帧分配器 | `alloc_pages(paddr, count)` 使用物理地址和页数。裸页为 Untyped，只走支持的 volatile 或整块操作，不能直接建引用。转为 Rust 管理的块时用 `pool_born(ptr, size, align)`，其中 size 是字节数。可用 `pool_died` 退回裸页，归还物理页用 `dealloc_pages`。DragonOS 立即建块，星绽保留裸页用途。 |
| 固定地址无分页堆 | `[[pool]]` 只适用于 `page_table = false`，name/base_addr/size 描述真实分配区。保留原生 allocator。 |
| 将对象交给调用方 | 成功后、初始化和交付之前调 `object_born`，传实际大小和对齐，把**返回的指针**交给调用方。对象可以在池中，或从裸页边界起。零大小、失败与清零路径按原接口单独核对。 |
| 回收、复用或扩缩 | 插入空闲链表之前调 `object_died_layout` 或无布局的 `object_died`，后续管理用返回的地址指针。池内 realloc 用 `object_realloc_begin/end` 包住原操作，失败也要结束通知并保留旧对象。虚拟连续、物理不连续的对象看 DragonOS 的 `vmap_born/died`。 |

分页时核对 `mirch/page_table.rs` 的四级、8 字节 PTE 和启动映射，不能假设支持任意 MMU。按镜像位置决定 `kernel_code_in_linear_map`。用 `set_root_page_table` 设置本 CPU 的物理根地址，通用寄存器文件不处理 CR3。`[tlb]` 下换根不会隐式刷新，按原生失效及跨核 shootdown 语义调用 `tlb_flush_addr/all`。整块访问的 `fault` 参数、用户态 `user_walk` 和普通 Rust 读写的缺页语义不同。

## 中断与调度

- 在 `[irq]` 设 `enabled = true` 才能注册入口，按复位状态设置 `enabled_at_start`。全机只调用一次 `register_irq_entry(fn(u8))`，在可能投递前就绪。由入口恢复架构 trap 语义并进入原生 handler。核对中断源、屏蔽、应答、返回时恢复和 `wait_for_interrupt(enable_irq)`，不要用解释器自测的 `test_raise_irq` 代替设备。
- 用 `trace` 或 `list_points` 确认投递。默认按基本块，`unit = "statement"` 可细到 MIR 语句。计数器催发本地定时器需先收到一次自然 tick。要固定程序点用 `[[irq.inject]]`，区分 raise 和 hold。查 `machine.rs`、`concurrency/scheduler.rs`、`mirch/irq_points.rs`。
- 任务创建用 `context_create`，保存返回 ID 到原生保存上下文的位置，调度器选定下一任务才 `context_switch`。传真实的栈顶和字节数，区间为 `[stack_end - stack_size, stack_end)`，避免复用已释放栈的 ID。
- `[smp].num_cpus` 只配置数量。从核由 `start_cpu` 启动，初始关中断，继承当前页表根。核实每核栈、CPU-local、IPI 和实际 AP 输出。用 `seed`、`switch_rate` 或 `[[smp.switch]]` 重放 CPU 交错，与 IRQ 的 `random_seed` 和 Miri seed 分开记录。

## 设备与用户态

- 对照 `mirch/bus.rs` 按物理窗口、宽度、端口和中断线配置设备。x86 端口走 `port_read/write`。RISC-V 常用 CLINT、PLIC、UART，注意当前 PLIC 只建模 hart 0 的 context 0。VirtIO 按 MMIO/PCI 区分寄存器和路由，核对驱动最终接受的 feature。
- `mirch/dma.rs` 要求在交出前 `dma_map(ptr, len, direction)`，收回时 `dma_unmap(ptr, len)`。按设备视角 0 读、1 写、2 双向。检查 ring、描述符、buffer 的范围及失败回滚。同步过宽和裸页缺少竞争检查均可能漏报。
- 在原生返回用户态处接 `user_step(ctx, pc, prev_ret, out)`，按 `shims/kmiri_user.rs` 处理系统调用、缺页重试、可中断运行、无分页访问授权和函数返回。维护真实保存的 PC、参数、返回值及 trap 帧。用 `[user] program` 指向步骤文件，断言内核返回结果。脚本不执行用户机器码。
