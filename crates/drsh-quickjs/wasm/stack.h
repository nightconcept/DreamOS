/*
 * Included first in QuickJS's C code for engine.wasm (scripts/web_build.py).
 *
 * QuickJS checks its stack against the C stack pointer. In wasm32 that is the
 * shadow stack in linear memory, while each C frame also takes room on the
 * browser's own stack, which QuickJS cannot see. A C function that recurses
 * with few locals in linear memory (JSON.parse, JSON.stringify,
 * Array.prototype.flat, a Proxy forwarding to its target, the parser) can then
 * end the browser's stack, and kill engine.wasm, before QuickJS throws its
 * RangeError. So each such function reserves some unused bytes on the shadow
 * stack where it checks the stack or makes its next step: then QuickJS's
 * check ends that recursion first, with a RangeError the app can catch.
 * The bytes per function were measured in Chromium and Firefox
 * ("Browser build" in docs/repo/architecture.md).
 */

#define DREAM_PAD(name, bytes)                                                 \
    do {                                                                       \
        char dream_pad[bytes];                                                 \
        if (__builtin_strncmp(__func__, name, sizeof(name)) == 0)              \
            __asm__ volatile("" : : "r"(dream_pad) : "memory");                \
    } while (0)

#define DREAM_PADS()                                                           \
    do {                                                                       \
        DREAM_PAD("js_parse_postfix_expr", 384);                               \
        DREAM_PAD("js_parse_statement_or_decl", 128);                          \
        DREAM_PAD("json_parse_value", 32);                                     \
        DREAM_PAD("internalize_json_property", 64);                            \
        DREAM_PAD("js_json_to_str", 80);                                       \
        DREAM_PAD("JS_FlattenIntoArray", 80);                                  \
        DREAM_PAD("js_proxy_getPrototypeOf", 128);                             \
        DREAM_PAD("js_proxy_setPrototypeOf", 128);                             \
        DREAM_PAD("js_proxy_isExtensible", 128);                               \
        DREAM_PAD("js_proxy_preventExtensions", 128);                          \
        DREAM_PAD("js_proxy_has", 128);                                        \
        DREAM_PAD("js_proxy_get_own_property_names", 128);                     \
        DREAM_PAD("js_proxy_define_own_property", 128);                        \
        DREAM_PAD("js_proxy_delete_property", 128);                            \
        DREAM_PAD("js_proxy_call_constructor", 128);                           \
    } while (0)

/*
 * The hooks: QuickJS's stack check, the Proxy traps' lookup of their handler
 * method, and the parser's next token. Each name is defined once (its first
 * argument is a type) and called with `rt`, `ctx` or `s`, which this tells
 * apart by pasting that first token; a call with any other first argument
 * does not compile.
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

#define next_token(first) DREAM_NEXT_##first)
#define DREAM_NEXT_JSParseState dream_next_token(JSParseState
#define DREAM_NEXT_s DREAM_NEXT(s
#define DREAM_NEXT(...) ({ DREAM_PADS(); dream_next_token(__VA_ARGS__); })
