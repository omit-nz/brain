# Script engine trial

For the plugin API's first slice. QuickJS-NG through `rquickjs` 0.15.0 (MIT), release build on macOS, 1 January 2027.

Limits set: 64 MB memory, 512 KB stack, a 1 s interrupt handler.

| Case | Result |
| --- | --- |
| The follow ups example, async host calls | runs, adds the step |
| Endless loop, also inside `try` and across `await` | interrupted at 1 s |
| Runaway regular expression | interrupted at 1 s |
| `indexOf` on a huge sparse array, `includes` on a huge array like | interrupted at 1 s |
| `join` on a sparse array of 2^28 | **not interrupted: ran 9.3 s and returned** |
| Memory growth, one 512 MB string | out of memory error |
| Endless recursion | stack size error |
| A promise that never settles | error, no hang |
| `import` and `import()` of `fs` | refused |
| Globals | the language's own, plus `DOMException`, `btoa`, `atob`, `performance`; no files, network or processes |

The stripped binary is 1.1 MB larger than an empty one. A clean build of the trial took 46 s.

## What follows

- The interrupt handler is not a hard time limit: some built in calls never poll it. A script runs in a child process of brain that brain kills at the deadline. That also keeps a fault in the C engine out of the caller's process.
- Not tried: Windows, Linux, and any other engine.

## The trial program

```rust
use rquickjs::{CatchResultExt, Context, Function, Module, Object, Runtime, function::Func};
use std::time::{Duration, Instant};

const EXAMPLE: &str = r#"
export async function run(brain) {
  for (const note of await brain.newNotes("meetings/"))
    for (const line of note.lines.filter(l => l.startsWith("I will")))
      await brain.work.add({ title: line, ref: note.id + line });
}
"#;

fn case(name: &str, src: &str) {
    let rt = Runtime::new().unwrap();
    rt.set_memory_limit(64 << 20);
    rt.set_max_stack_size(512 << 10);
    let end = Instant::now() + Duration::from_secs(1);
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > end)));
    let ctx = Context::full(&rt).unwrap();
    let t = Instant::now();
    let out = ctx.with(|ctx| {
        let r = (|| -> rquickjs::Result<String> {
            let (m, p) = Module::declare(ctx.clone(), "main", src)?.eval()?;
            p.finish::<()>()?;
            let brain = Object::new(ctx.clone())?;
            brain.set("newNotes", ctx.eval::<Function, _>(
                "(async (f) => [{id: 'n1', lines: ['I will send it', 'other']}])")?)?;
            let work = Object::new(ctx.clone())?;
            work.set("add", Func::from(|o: Object| -> rquickjs::Result<()> {
                println!("  added: {}", o.get::<_, String>("title")?);
                Ok(())
            }))?;
            brain.set("work", work)?;
            let run: Function = m.get("run")?;
            let v: rquickjs::Value = run.call((brain,))?;
            match v.clone().into_promise() {
                Some(p) => p.finish::<rquickjs::Value>().map(|v| format!("{:?}", v.as_string().map(|s| s.to_string()))),
                None => Ok("sync".into()),
            }
        })();
        match r.catch(&ctx) {
            Ok(s) => format!("ok {s}"),
            Err(e) => format!("err {}", e.to_string().lines().next().unwrap_or("")),
        }
    });
    println!("{name}: {out} ({:?})", t.elapsed());
}

fn wrap(body: &str) -> String {
    format!("export async function run(brain) {{ {body} }}")
}

fn main() {
    case("example", EXAMPLE);
    case("loop", &wrap("for(;;){}"));
    case("loop in try", &wrap("for(;;){ try { for(;;){} } catch (e) {} }"));
    case("promise loop", &wrap("const f = async () => { for(;;) await 0; }; await f();"));
    case("regex", &wrap("/(a+)+b/.test('a'.repeat(60))"));
    case("heap", &wrap("const a=[]; for(;;) a.push(new Array(100000).fill(1));"));
    case("one big alloc", &wrap("'a'.repeat(1<<29)"));
    case("recursion", &wrap("const f=()=>f(); f()"));
    case("never settles", &wrap("await new Promise(() => {})"));
    case("import", "import x from 'fs'; export function run() {}");
    case("dyn import", &wrap("await import('fs')"));
    case("sparse indexOf", &wrap("const a=[]; a.length=2**31; a.indexOf(1)"));
    case("array-like some", &wrap("Array.prototype.includes.call({length: 2**40}, 1)"));
    case("sparse join", &wrap("const a=[]; a.length=2**28; a.join('')"));
    case("globals", &wrap("return Object.getOwnPropertyNames(globalThis).join(' ')"));
}
```
