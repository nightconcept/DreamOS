// {{name}}: a tool, made by `new tool {{name}}`. A tool is a command of drsh:
// run it alone (`{{name}}`), with args and flags (`{{name}} Ada --loud`), or
// at the end of a pipeline (`ls | {{name}}`). `help {{name}}` shows its params.
// Dream reads this file again on each call: an edit takes effect on the next.
// The types are in /sys/apps.d.ts. There is no import: `command` is a global.

export default command({
  // The command's name. It must be the name of its folder, /apps/{{name}}.
  name: "{{name}}",
  // One line that says what it does. `apps` and `help {{name}}` show it.
  description: "Say hello, and count the items of the input",
  // Each param is an argument by position or a flag: `{{name}} --who Ada`.
  // A type is any, string, int, float, number, bool, filesize, duration,
  // datetime, list, record or table. A bool is a switch, false by default.
  params: {
    who: { type: "string", default: "world", description: "Who to greet" },
    loud: { type: "bool", description: "Greet in capitals" },
  },
  // run gets copies of the args (one field per param) and of the pipeline
  // input (null with no input), and returns a value. A list of records
  // shows as a table. It is a pure transform: no files, no network.
  run(args, input) {
    const greeting = `hello, ${args.who}`;
    const said = args.loud ? greeting.toUpperCase() : greeting;
    if (input === null) return said;
    // With input, a record: the greeting and how many items came in.
    const items = Array.isArray(input) ? input.length : 1;
    return { greeting: said, items };
  },
});
