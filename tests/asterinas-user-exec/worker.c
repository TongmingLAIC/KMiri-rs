/* /worker of init.c: prints a line and exits with code 7 if it is not the
 * init process. `_start` is its only function, so that it is at the start of
 * the text, which the link puts at 0x801000: the entry point that kmiri.toml
 * gives for the steps of worker.steps.toml.
 *
 * gcc -static -nostdlib -O1 -fno-stack-protector -fno-pie -no-pie -Wl,-Ttext=0x801000 -o worker worker.c
 */
#define SC(r, n, a, b, c) \
    __asm__ volatile("syscall" : "=a"(r) : "a"((long)(n)), "D"((long)(a)), "S"((long)(b)), "d"((long)(c)) : "rcx", "r11", "memory")
void _start(void) {
    long w, pid, r;
    SC(w, 1, 1, "worker: runs\n", 13);
    SC(pid, 39, 0, 0, 0);
    SC(r, 231, w == 13 && pid > 1 ? 7 : 8, 0, 0);
    for (;;) {}
}
