# 移植时核对的实现约束

下文原语省略 `kern_miri_` 前缀。完整语义在 `book/src/core-design/kernel-interface-semantics.md`，这里只列移植时容易出错的地方。除配置文件外，以下解释器文件相对 `kmiri/src/`。

## 入口和地址布局

- 查 `eval.rs::entry_fn`。rustc 已选出的入口优先。裸机 `#![no_main]` 可用 `#[unsafe(no_mangle)] fn miri_start(argc: isize, argv: *const *const u8) -> isize`，是安全 Rust ABI。先查本 crate，再查依赖中的唯一导出。让它完成原生入口汇编必需的状态建立，转入同一个 Rust 初始化函数。保留 panic、退出与 idle 语义。
- 45 个原语都是 `extern "Rust"`，签名从书里抄。`shims/kmiri_sig.rs` 只核对调用约定、非变参和参数个数，参数类型写错查不出来。
- 没有机器描述（`-Zkmiri-toml`）时没有页表，也没有设备，依赖页表的内核会在启动初期停下。
- 从同一配置的原生链接脚本和 ELF（如 `llvm-nm -n`）列出区间。对照 `mirch/config.rs`、`mirch/config_toml.rs`。显式选择 `page_table`，必填的 `total_mem_size` 是物理地址上限。高基址无 MMU 板需覆盖 RAM 末端并为解释器自顶向下的分配留空间。不要照抄另一块板的容量。显式 `[[memory_map]]` 的 base、len 按页对齐，非空、不重叠，usable 连续覆盖从 0 开始的解释器内核镜像，遗漏范围是空洞。
- 引导信息在启动信息表里：`miri_start(argc, argv)` 的 `argv[argc + 1]` 指向它，有 CPU 数、内存图、设备、命令行、初始内存盘、控制台寄存器的指针和启动页表的根，格式见书里的“启动信息表”。入口第一件事就是存下这个指针，之后才能输出。没有 ACPI 表和设备树；只认设备树的内核在移植层里用这张表拼一棵，见 DragonOS 的 `init/device_tree.rs`。
- `[layout]` 解决固定符号取址，不能执行外部函数。仅取地址的汇编标签和实际会调用的函数要分开处理。对 linker 收集的同尺寸静态项用 `[[link_section]]` 的 name/start/end。见 `shims/extern_static.rs`，数组是只读副本，导出符号顺序未必等于链接顺序。每 CPU 数据优先用移植层里以 `current_cpu()` 为下标的静态数组；内核把每 CPU 变量放在链接段里、给每个从核拷一份的，用 `link_section_copy`，避免跨独立静态分配直接 memcpy。
- `[[kalloc]]` 提供固定地址的分配，可用 file 预装镜像，也可为驱动持有的寄存器窗口引用提供有效后备。设备本身仍要单独配置。相对路径从机器描述所在目录算起。
- 关机用 `power_off(code)`，`code` 成为退出码，约定 0 正常，内核自报失败用 2。1 是 KMiri 报错，101 是 KMiri 自己崩溃。

## 分配器与页表

查 `mirch/physical_mem.rs`、`alloc_addresses/kernel_object.rs`，以地址类型和所有权交接选择通知。内核自己的分配器原样运行，KMiri 不替它选地址。

| 原生事件 | 接入方式 |
| --- | --- |
| 有页帧分配器 | `alloc_pages(paddr, count)` 使用物理地址和页数。裸页只能用 volatile 读写和三个整块原语碰，不能直接建引用。转为 Rust 管理的块时用 `pool_born(ptr, size, align)`，其中 size 是字节数。可用 `pool_died` 退回裸页，归还物理页用 `dealloc_pages`。DragonOS 立即建块，星绽保留裸页用途。 |
| 固定地址无分页堆 | `[[pool]]` 只适用于 `page_table = false`，name/base_addr/size 描述真实分配区。保留原生 allocator。 |
| 将对象交给调用方 | 成功后、初始化和交付之前调 `object_born`，传实际大小和对齐，把**返回的指针**交给调用方。对象可以在块中，或从裸页边界起。零大小、失败与清零路径按原接口单独核对。 |
| 回收、复用或扩缩 | 插入空闲链表之前调 `object_died(ptr, size, align)`，传释放接口收到的布局；接口不给布局（如 C 的 `free`）就两个都填 `usize::MAX`，在移植层里起名 `LAYOUT_UNKNOWN`。后续管理用返回的地址指针。块内 realloc 用 `object_realloc_begin/end` 包住原操作，失败也要结束通知并保留旧对象。虚拟连续、物理不连续的内存在映射好之后同样用 `pool_born`，解除映射之前 `pool_died`，看 DragonOS 的 vmalloc。 |

有页表时只有一种格式：四级、每项 8 字节、4 KiB 页，各位含义见书里的“KMiri 页表格式”和 `mirch/page_table.rs`。移植层提供这种格式的表项类型，建表、释放、冲刷的次序留给内核原有代码。按镜像位置决定 `kernel_code_in_linear_map`。用 `set_root_page_table` 设置本 CPU 的根；没有读回来的原语，移植层每 CPU 记一份：0 号 CPU 的初值在启动信息表里，从核的由启动它的 CPU 在 `start_cpu` 之前写好，换根和记录之间关中断。`[tlb]` 下换根不会隐式冲刷，由移植层按需调用 `tlb_flush_addr/all`，跨 CPU 冲刷由内核发核间中断完成。`copy` 和两个原子原语的 `fault` 参数、用户程序的访问和普通 Rust 读写的缺页语义不同：只有前两者会把缺页交回内核，普通读写查不到映射就报错。

## 中断与定时器

- 开机时每个 CPU 的中断总开关都关着，设备中断线都屏蔽着。在第一次开中断之前调用一次 `register_irq_entry(fn(kind: u32, line: u32))`，整机只能登记一次。`kind` 为 0 定时器、1 核间中断、2 设备线。由入口转到内核原有的中断处理路径。
- **定时器**是每 CPU 一个绝对到期时间，到期后一直挂起。处理函数里要用 `timer_set` 设下一次，或用 `u64::MAX` 取消，否则一开中断又进来。
- **核间中断**不带类型，投递前重复发送合并成一次。要分类型时，发送方先在目标 CPU 的位图里置位再 `ipi_send`，接收方原子地取走。
- **设备线**固定送 0 号 CPU，内核不能改；内核要设别的 CPU 时返回错误。按电平处理：启用时用 `irq_line_set_masked(line, false)` 放开。驱动不清设备的中断状态，就会反复进中断；内核不调 `irq_line_ack`，这条线就不再投递。
- 入口里只记下来源、以后再处理的内核，入口返回后定时器还挂着，会对同一次到期再投递一次。在入口里先取消定时器，或处理之前保持关中断。设备线在处理之前不要应答。
- `wait_for_interrupt(enable_irq)` 不能在中断处理函数里调用。出错后的停机循环用 `cpu_stop`。
- 用 `[irq] trace` 或 `list_points` 确认投递。默认在基本块开头投递，`unit = "statement"` 可细到语句。`tick_interval_basic_blocks`、`inject_at_basic_blocks` 和随机注入是让已经设好的定时器提前到期，定时器没设时不起作用。要固定程序点用 `[[irq.inject]]`，`mode` 区分 raise（默认，让定时器在该点到期）和 hold（把机器自己产生的中断推迟到该点）。raise 只能用于定时器；核间中断（`source = "ipi"`）和设备线（`source = 线号`）只能 hold，否则启动时报错。查 `mirch/irq.rs`、`mirch/irq_points.rs`。

## 上下文与多核

- 任务创建用 `context_create(func, arg, stack_end, stack_size)`，把返回的号存到原生保存上下文的位置，调度器选定下一任务才 `context_switch`。传真实的栈顶和字节数，区间为 `[stack_end - stack_size, stack_end)`。归还栈的那条路上要有通知（`object_died`、`pool_died` 或 `dealloc_pages`），否则 KMiri 不知道上下文已经结束。
- 没有“退出”原语：栈的内存归还时上下文结束。不要在任务还在自己的栈上运行时归还它的栈，也不要复用已释放栈的号。
- `jump(pc, regs, nregs)` 从保存的程序位置继续，供返回到被打断或尚未开始的内核代码使用，不会返回。
- `[smp].num_cpus` 只配置数量。从核由 `start_cpu` 启动，初始关中断，继承当前页表根。核实每核栈、每 CPU 数据、核间中断和从核的实际输出。用 `seed`、`switch_rate` 或 `[[smp.switch]]` 重放 CPU 交错，与 `[irq]` 的 `random_seed` 和 Miri 种子分开记录。

## 设备与用户程序

- 设备只有 virtio-mmio：块设备、控制台、网卡、随机数、显卡、键盘，加空插槽，每个写明 `base_addr` 和 `irq`。从启动信息表里找到它们，或像固定板级布局的内核那样写成常量，两边保持一致。没有 PCI、x86 端口、串口芯片和真实中断控制器，写了旧的平台设备段会报错。核对驱动最终接受的 feature。
- 交出缓冲区之前 `dma_map(daddr, ptr, len, dir)`，收回时 `dma_unmap(daddr, len)`，后者必须和一条还在的登记完全相同。方向按设备视角：0 设备只读，1 设备只写，2 都可以。没有地址转换的机器上 `daddr` 是物理地址；`dma_translation = true` 时是内核自己分配的设备地址。检查队列、描述符、缓冲区的范围及失败回滚。
- 内核返回用户态处，关着中断改调 `user_step(ctx, pos, why)`。`pos` 是程序从哪接着跑（`pc`、`sp`、`tls`、四个 `values`），内核要像保存真实寄存器那样保存它；`why` 是它为什么进内核：种类 0 系统调用、1 缺页、2 中断（字里是哪种中断和线号，取走它就等于投递，直接调内核处理用户态中断的路径，不经过登记的入口）、3 请移植层判断访问权限（只在没有页表时）。细节见 `shims/kmiri_user.rs` 开头。用 `[user] program` 指向步骤文件，用 `expect`、`check` 断言内核返回的结果。用户程序的机器码不执行。
