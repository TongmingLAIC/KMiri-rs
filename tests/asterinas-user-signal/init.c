/* The init program of the steps of init.steps.toml, for a native run (made
 * from them): signal handlers, called by the kernel before kill returns and in
 * the middle of a blocking read that it then restarts, which return to a
 * restorer that calls rt_sigreturn; a futex wake that is tried again until it
 * reaches the child waiting in a shared page. Each step prints what it got.
 *
 * Under KMiri it is in the initramfs, which the kernel loads as its init
 * process, but it does not run: the steps make the same system calls, those of
 * the handlers in the `[[handler]]` tables.
 *
 * gcc -static -nostdlib -O1 -fno-stack-protector -fno-pie -no-pie -o init init.c
 * python3 ../asterinas-user/mkcpio.py initrd.cpio init=init
 */
static long sc(long n, long a, long b, long c, long d, long e, long f) {
    long r; register long r10 __asm__("r10") = d, r8 __asm__("r8") = e, r9 __asm__("r9") = f;
    __asm__ volatile("syscall" : "=a"(r) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
    return r; }
/* clone(2) for a thread: the child calls fn on its new stack, and fn never returns. */
static long clone_thread(long flags, long stack, long ptid, long ctid, long tls, void (*fn)(void)) {
    long r; register long r10 __asm__("r10") = ctid, r8 __asm__("r8") = tls; register void (*r9)(void) __asm__("r9") = fn;
    __asm__ volatile("syscall\n\ttest %%rax, %%rax\n\tjnz 1f\n\tcall *%%r9\n1:" : "=a"(r) : "a"(56L), "D"(flags), "S"(stack), "d"(ptid), "r"(r10), "r"(r8), "r"(r9) : "rcx", "r11", "memory");
    return r; }
static void step(const char *who, long n, const char *what, long v) { char line[160]; int ln = 0;
#define ADD(s) for (const char *q = (s); *q && ln < 158; q++) line[ln++] = *q;
    char b[24]; int i;
    ADD("[native] ") ADD(who) ADD("step ")
    i = 23; b[i--] = 0; { unsigned long u = n; do { b[i--] = '0' + u % 10; u /= 10; } while (u); } ADD(b + i + 1)
    ADD(": ") ADD(what)
    i = 23; b[i--] = 0; { int neg = v < 0; unsigned long u = neg ? -(unsigned long)v : v; do { b[i--] = '0' + u % 10; u /= 10; } while (u); if (neg) b[i--] = '-'; } ADD(b + i + 1)
    line[ln++] = '\n'; sc(1, 1, (long)line, ln, 0, 0, 0); }
static volatile long v_arg;
static volatile long v_arg_1;
static volatile long v_arg_2;
static volatile long v_buf;
static volatile long v_child;
static volatile long v_from10;
static volatile long v_from12;
static volatile long v_pid;
static volatile long v_rfd;
static volatile long v_shm;
static volatile long v_signo10;
static volatile long v_signo12;
static volatile long v_st;
static volatile long v_st2;
static volatile long v_waiter;
static volatile long v_wfd;
static void C_sender(void);
static void C_waiter(void);
static void H_on_usr1(long a0, long a1, long a2);
static void H_on_usr2(long a0, long a1, long a2);
void H_restorer(long a0, long a1, long a2);
__asm__(".text\n.globl H_restorer\nH_restorer:\n\tmov $15, %eax\n\tsyscall\n");
static void C_sender(void) {
    L0: ;
    { long r = sc(35, (v_buf + (long)(0x510UL)), (long)(0UL), 0, 0, 0, 0);
      step("sender ", 0, "returned ", r);
      if (r != (long)(0UL)) step("sender ", 0, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L1: ;
    { long r = sc(62, (v_pid), (long)(12UL), 0, 0, 0, 0);
      step("sender ", 1, "returned ", r);
      if (r != (long)(0UL)) step("sender ", 1, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L2: ;
    { long r = sc(1, (v_wfd), (v_buf + (long)(0x520UL)), (long)(1UL), 0, 0, 0);
      step("sender ", 2, "returned ", r);
      if (r != (long)(1UL)) step("sender ", 2, "EXPECT-FAIL wanted ", (long)(1UL));
    }
    L3: ;
    step("sender ", 3, "exit_group ", (long)(0UL));
    { long r = sc(231, (long)(0UL), 0, 0, 0, 0, 0);
      step("sender ", 3, "returned ", r);
    }
    L4: ;
    for (;;) {}
}
static void C_waiter(void) {
    L0: ;
    { long r = sc(202, (v_shm), (long)(0UL), (long)(0UL), (long)(0UL), (long)(0UL), (long)(0UL));
      step("waiter ", 0, "returned ", r);
      if (r != (long)(0UL)) goto L0;
    }
    L1: ;
    step("waiter ", 1, "exit_group ", (long)(5UL));
    { long r = sc(231, (long)(5UL), 0, 0, 0, 0, 0);
      step("waiter ", 1, "returned ", r);
    }
    L2: ;
    for (;;) {}
}
static void H_on_usr1(long a0, long a1, long a2) {
    v_arg = a0; v_arg_1 = a1; v_arg_2 = a2;
    L0: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_1); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr1 ", 0, "loaded ", (long)r);
      v_signo10 = (long)r;
      if ((long)r != (long)(10UL)) step("on_usr1 ", 0, "EXPECT-FAIL wanted ", (long)(10UL));
    }
    L1: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_1 + (long)(16UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr1 ", 1, "loaded ", (long)r);
      v_from10 = (long)r;
      if ((long)r != (v_pid)) step("on_usr1 ", 1, "EXPECT-FAIL wanted ", (v_pid));
    }
    L2: ;
    { static const unsigned char d[] = {117,115,114,49}; unsigned char *p = (unsigned char *)(v_buf + (long)(0x100UL)); for (int k = 0; k < 4; k++) p[k] = d[k]; step("on_usr1 ", 2, "wrote ", 4); }
    L3: ;
    { unsigned long vv = (v_arg); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(0x110UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("on_usr1 ", 3, "wrote ", 8); }
    L4: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x110UL)); unsigned long r = 0; for (int k = 8 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr1 ", 4, "loaded ", (long)r);
      if ((long)r != (long)(10UL)) step("on_usr1 ", 4, "EXPECT-FAIL wanted ", (long)(10UL));
    }
    L5: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_2 + (long)(16UL)); unsigned long r = 0; for (int k = 8 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr1 ", 5, "loaded ", (long)r);
      if ((long)r != (v_buf + (long)(0x1000UL))) step("on_usr1 ", 5, "EXPECT-FAIL wanted ", (v_buf + (long)(0x1000UL)));
    }
    L6: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_2 + (long)(32UL)); unsigned long r = 0; for (int k = 8 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr1 ", 6, "loaded ", (long)r);
      if ((long)r != ((long)(0x800UL))) step("on_usr1 ", 6, "EXPECT-FAIL wanted ", ((long)(0x800UL)));
    }
    L7: ;
    return;
    L8: ;
}
static void H_on_usr2(long a0, long a1, long a2) {
    v_arg = a0; v_arg_1 = a1; v_arg_2 = a2;
    L0: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_1); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr2 ", 0, "loaded ", (long)r);
      v_signo12 = (long)r;
      if ((long)r != (long)(12UL)) step("on_usr2 ", 0, "EXPECT-FAIL wanted ", (long)(12UL));
    }
    L1: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_1 + (long)(16UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr2 ", 1, "loaded ", (long)r);
      v_from12 = (long)r;
      if ((long)r != (v_child)) step("on_usr2 ", 1, "EXPECT-FAIL wanted ", (v_child));
    }
    L2: ;
    { static const unsigned char d[] = {117,115,114,50}; unsigned char *p = (unsigned char *)(v_buf + (long)(0x180UL)); for (int k = 0; k < 4; k++) p[k] = d[k]; step("on_usr2 ", 2, "wrote ", 4); }
    L3: ;
    { unsigned long vv = (v_arg); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(0x190UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("on_usr2 ", 3, "wrote ", 8); }
    L4: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x190UL)); unsigned long r = 0; for (int k = 8 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr2 ", 4, "loaded ", (long)r);
      if ((long)r != (long)(12UL)) step("on_usr2 ", 4, "EXPECT-FAIL wanted ", (long)(12UL));
    }
    L5: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_2 + (long)(16UL)); unsigned long r = 0; for (int k = 8 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr2 ", 5, "loaded ", (long)r);
      if ((long)r != (v_buf + (long)(0x1000UL))) step("on_usr2 ", 5, "EXPECT-FAIL wanted ", (v_buf + (long)(0x1000UL)));
    }
    L6: ;
    { volatile unsigned char *p = (unsigned char *)(v_arg_2 + (long)(32UL)); unsigned long r = 0; for (int k = 8 - 1; k >= 0; k--) r = r << 8 | p[k]; step("on_usr2 ", 6, "loaded ", (long)r);
      if ((long)r != ((long)(0x800UL))) step("on_usr2 ", 6, "EXPECT-FAIL wanted ", ((long)(0x800UL)));
    }
    L7: ;
    return;
    L8: ;
}
void _start(void) {
    L0: ;
    { long r = sc(9, (long)(0UL), (long)(0x2000UL), (long)(3UL), (long)(0x22UL), (long)(-1L), (long)(0UL));
      step("", 0, "returned ", r);
      v_buf = r;
      if (!(r > (long)(0UL))) step("", 0, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L1: ;
    { unsigned long vv = (long)(1000000UL); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(0x508UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 1, "wrote ", 8); }
    L2: ;
    { unsigned long vv = (long)(20000000UL); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(0x518UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 2, "wrote ", 8); }
    L3: ;
    { static const unsigned char d[] = {122}; unsigned char *p = (unsigned char *)(v_buf + (long)(0x520UL)); for (int k = 0; k < 1; k++) p[k] = d[k]; step("", 3, "wrote ", 1); }
    L4: ;
    { unsigned long vv = (v_buf + (long)(0x1000UL)); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(0x540UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 4, "wrote ", 8); }
    L5: ;
    { unsigned long vv = (long)(0x800UL); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(0x550UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 5, "wrote ", 8); }
    L6: ;
    { long r = sc(131, (v_buf + (long)(0x540UL)), (long)(0UL), 0, 0, 0, 0);
      step("", 6, "returned ", r);
      if (r != (long)(0UL)) step("", 6, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L7: ;
    { unsigned long vv = ((long)H_on_usr1); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 7, "wrote ", 8); }
    L8: ;
    { unsigned long vv = (long)(0x14000004UL); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(8UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 8, "wrote ", 8); }
    L9: ;
    { unsigned long vv = ((long)H_restorer); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(16UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 9, "wrote ", 8); }
    L10: ;
    { unsigned long vv = (long)(0UL); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf + (long)(24UL)); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 10, "wrote ", 8); }
    L11: ;
    { long r = sc(13, (long)(10UL), (v_buf), (long)(0UL), (long)(8UL), 0, 0);
      step("", 11, "returned ", r);
      if (r != (long)(0UL)) step("", 11, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L12: ;
    { unsigned long vv = ((long)H_on_usr2); unsigned char d[8]; for (int k = 0; k < 8; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_buf); for (int k = 0; k < 8; k++) p[k] = d[k]; step("", 12, "wrote ", 8); }
    L13: ;
    { long r = sc(13, (long)(12UL), (v_buf), (long)(0UL), (long)(8UL), 0, 0);
      step("", 13, "returned ", r);
      if (r != (long)(0UL)) step("", 13, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L14: ;
    { long r = sc(39, 0, 0, 0, 0, 0, 0);
      step("", 14, "returned ", r);
      v_pid = r;
      if (!(r > (long)(0UL))) step("", 14, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L15: ;
    { long r = sc(62, (v_pid), (long)(10UL), 0, 0, 0, 0);
      step("", 15, "returned ", r);
      if (r != (long)(0UL)) step("", 15, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L16: ;
    { static const unsigned char d[] = {117,115,114,49}, m[] = {255,255,255,255}; volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x100UL)); int bad = -1; for (int k = 0; k < 4; k++) if ((p[k] ^ d[k]) & m[k]) { bad = k; break; } if (bad < 0) step("", 16, "checked ", 4); else step("", 16, "CHECK-FAIL at byte ", bad); }
    L17: ;
    { long r = sc(293, (v_buf + (long)(0x200UL)), (long)(0UL), 0, 0, 0, 0);
      step("", 17, "returned ", r);
      if (r != (long)(0UL)) step("", 17, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L18: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x200UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("", 18, "loaded ", (long)r);
      v_rfd = (long)r;
      if (!((long)r >= (long)(0UL))) step("", 18, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L19: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x204UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("", 19, "loaded ", (long)r);
      v_wfd = (long)r;
      if (!((long)r >= (long)(0UL))) step("", 19, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L20: ;
    { long r = sc(57, 0, 0, 0, 0, 0, 0);
      if (r == 0) { v_child = 0; C_sender(); }
      step("", 20, "returned ", r);
      v_child = r;
      if (!(r > (long)(0UL))) step("", 20, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L21: ;
    { long r = sc(0, (v_rfd), (v_buf + (long)(0x300UL)), (long)(1UL), 0, 0, 0);
      step("", 21, "returned ", r);
      if (r != (long)(1UL)) step("", 21, "EXPECT-FAIL wanted ", (long)(1UL));
    }
    L22: ;
    { static const unsigned char d[] = {122}, m[] = {255}; volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x300UL)); int bad = -1; for (int k = 0; k < 1; k++) if ((p[k] ^ d[k]) & m[k]) { bad = k; break; } if (bad < 0) step("", 22, "checked ", 1); else step("", 22, "CHECK-FAIL at byte ", bad); }
    L23: ;
    { static const unsigned char d[] = {117,115,114,50}, m[] = {255,255,255,255}; volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x180UL)); int bad = -1; for (int k = 0; k < 4; k++) if ((p[k] ^ d[k]) & m[k]) { bad = k; break; } if (bad < 0) step("", 23, "checked ", 4); else step("", 23, "CHECK-FAIL at byte ", bad); }
    L24: ;
    { long r = sc(61, (v_child), (v_buf + (long)(0x400UL)), (long)(0UL), (long)(0UL), 0, 0);
      step("", 24, "returned ", r);
      if (r != (v_child)) step("", 24, "EXPECT-FAIL wanted ", (v_child));
    }
    L25: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x400UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("", 25, "loaded ", (long)r);
      v_st = (long)r;
      if ((long)r != (long)(0UL)) step("", 25, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L26: ;
    { long r = sc(9, (long)(0UL), (long)(0x1000UL), (long)(3UL), (long)(0x21UL), (long)(-1L), (long)(0UL));
      step("", 26, "returned ", r);
      v_shm = r;
      if (!(r > (long)(0UL))) step("", 26, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L27: ;
    { unsigned long vv = (long)(0UL); unsigned char d[4]; for (int k = 0; k < 4; k++) d[k] = vv >> (8 * k); unsigned char *p = (unsigned char *)(v_shm); for (int k = 0; k < 4; k++) p[k] = d[k]; step("", 27, "wrote ", 4); }
    L28: ;
    { long r = sc(57, 0, 0, 0, 0, 0, 0);
      if (r == 0) { v_waiter = 0; C_waiter(); }
      step("", 28, "returned ", r);
      v_waiter = r;
      if (!(r > (long)(0UL))) step("", 28, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    L29: ;
    { long r = sc(202, (v_shm), (long)(1UL), (long)(1UL), (long)(0UL), (long)(0UL), (long)(0UL));
      step("", 29, "returned ", r);
      if (r != (long)(1UL)) goto L33;
    }
    L30: ;
    { long r = sc(61, (v_waiter), (v_buf + (long)(0x400UL)), (long)(0UL), (long)(0UL), 0, 0);
      step("", 30, "returned ", r);
      if (r != (v_waiter)) step("", 30, "EXPECT-FAIL wanted ", (v_waiter));
    }
    L31: ;
    { volatile unsigned char *p = (unsigned char *)(v_buf + (long)(0x400UL)); unsigned long r = 0; for (int k = 4 - 1; k >= 0; k--) r = r << 8 | p[k]; step("", 31, "loaded ", (long)r);
      v_st2 = (long)r;
      if ((long)r != (long)(0x500UL)) step("", 31, "EXPECT-FAIL wanted ", (long)(0x500UL));
    }
    L32: ;
    step("", 32, "exit_group ", (long)(0UL));
    { long r = sc(231, (long)(0UL), 0, 0, 0, 0, 0);
      step("", 32, "returned ", r);
    }
    L33: ;
    { long r = sc(35, (v_buf + (long)(0x500UL)), (long)(0UL), 0, 0, 0, 0);
      step("", 33, "returned ", r);
      if (r != (long)(0UL)) step("", 33, "EXPECT-FAIL wanted ", (long)(0UL));
    }
    goto L29;
    L34: ;
    for (;;) {}
}
