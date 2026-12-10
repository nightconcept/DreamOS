/*
 * Included first in QuickJS's C code for engine.wasm (scripts/web_build.py),
 * which also passes -fstack-protector-all and
 * -finstrument-function-entry-bare.
 *
 * QuickJS checks its stack against the C stack pointer. In wasm32 that is the
 * shadow stack in linear memory, while each C frame also takes room on the
 * browser's own stack, which QuickJS cannot see. A C recursion with few bytes
 * in linear memory per frame could then end the browser's stack, and kill
 * engine.wasm, before QuickJS throws its RangeError. So:
 *
 * - Every C frame counts on the shadow stack. The stack protector gives
 *   every function a frame whose epilogue restores the stack pointer it
 *   saved, and the entry hook below lowers the stack pointer by
 *   DREAM_FRAME_BYTES after that save: each live frame holds those bytes
 *   until it returns. QuickJS's own check then sees the depth in frames,
 *   whatever the recursion.
 * - Every C recursion passes a check. QuickJS checks in every recursive
 *   function and in js_call_c_function, which every call of a C function
 *   goes through, except the fast path of JS_IteratorNext2 (iterator
 *   helpers and Iterator.concat calling the next iterator directly). The
 *   hook below checks there.
 * - A few recursions have large frames on the browser's stack: they reserve
 *   more bytes where they check (DREAM_PADS).
 *
 * The bytes were measured in Chromium and Firefox ("Browser build" in
 * docs/repo/architecture.md). web_build.py fails if a name below is not in
 * the QuickJS source it builds.
 */

#define DREAM_FRAME_BYTES 48
#define DREAM_STR_(x) #x
#define DREAM_STR(x) DREAM_STR_(x)

__attribute__((weak, no_instrument_function, no_stack_protector)) void
__cyg_profile_func_enter_bare(void) {
    __asm__ volatile("global.get __stack_pointer\n\t"
                     "i32.const " DREAM_STR(DREAM_FRAME_BYTES) "\n\t"
                     "i32.sub\n\t"
                     "global.set __stack_pointer" ::: "memory");
}

#define DREAM_PAD(name, bytes)                                                 \
    do {                                                                       \
        char dream_pad[bytes];                                                 \
        if (__builtin_strncmp(__func__, name, sizeof(name)) == 0)              \
            __asm__ volatile("" : : "r"(dream_pad) : "memory");                \
    } while (0)

#define DREAM_PADS()                                                           \
    do {                                                                       \
        DREAM_PAD("js_json_to_str", 48);                                       \
        DREAM_PAD("JS_FlattenIntoArray", 32);                                  \
        DREAM_PAD("js_proxy_get_own_property_names", 128);                     \
    } while (0)

/*
 * The hooks: QuickJS's stack check, the Proxy traps' lookup of their handler
 * method, and JS_IteratorNext2. Each is defined once (its first argument is
 * a type) and called with `rt`, `ctx` or `s`, which this tells apart by
 * pasting that first token; a call with any other first argument does not
 * compile.
 */
#define js_check_stack_overflow(first, ...) DREAM_CHECK_##first, __VA_ARGS__)
#define DREAM_CHECK_JSRuntime dream_check_stack_overflow(JSRuntime
#define DREAM_CHECK_rt DREAM_CHECK(rt
#define DREAM_CHECK_ctx DREAM_CHECK(ctx
#define DREAM_CHECK_s DREAM_CHECK(s
#define DREAM_CHECK(...) ({ DREAM_PADS(); dream_check_stack_overflow(__VA_ARGS__); })

#define get_proxy_method(first, ...) DREAM_PROXY_##first, __VA_ARGS__)
#define DREAM_PROXY_JSContext dream_get_proxy_method(JSContext
#define DREAM_PROXY_ctx DREAM_PROXY(ctx
#define DREAM_PROXY(...) ({ DREAM_PADS(); dream_get_proxy_method(__VA_ARGS__); })

#define JS_IteratorNext2(first, ...) DREAM_NEXT_##first, __VA_ARGS__)
#define DREAM_NEXT_JSContext dream_JS_IteratorNext2(JSContext
#define DREAM_NEXT_ctx DREAM_NEXT(ctx
#define DREAM_NEXT(c, obj, method, argc, argv, pdone)                          \
    (js_check_stack_overflow(c->rt, 0)                                         \
         ? (*(pdone) = 0, JS_ThrowStackOverflow(c))                            \
         : dream_JS_IteratorNext2(c, obj, method, argc, argv, pdone))
