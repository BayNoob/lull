// Smoke test for docs/assets/lull-playground.wasm: loads the wasm bridge the
// same way the playground page does, runs every sample from docs/playground.js,
// and checks the sandbox policy and error envelopes.
//
// Usage: node scripts/playground/test-playground.js

"use strict";

const fs = require("fs");
const path = require("path");

const root = path.resolve(__dirname, "..", "..");
const wasmPath = path.join(root, "docs", "assets", "lull-playground.wasm");
const jsPath = path.join(root, "docs", "playground.js");

let failures = 0;

function check(name, condition, detail) {
  if (condition) {
    console.log("ok   " + name);
  } else {
    failures += 1;
    console.log("FAIL " + name + (detail ? " — " + detail : ""));
  }
}

function extractSamples() {
  const source = fs.readFileSync(jsPath, "utf8");
  const samples = {};
  const re = /^    (\w+): String\.raw`([\s\S]*?)`,$/gm;
  let match;
  while ((match = re.exec(source)) !== null) {
    samples[match[1]] = match[2];
  }
  return samples;
}

(async () => {
  const bytes = fs.readFileSync(wasmPath);
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const ex = instance.exports;
  const decoder = new TextDecoder();

  function run(source) {
    const encoded = new TextEncoder().encode(source);
    const capacity = ex.lull_input_capacity();
    if (encoded.length > capacity) {
      throw new Error("source exceeds input capacity");
    }
    const ptr = ex.lull_input_ptr();
    new Uint8Array(ex.memory.buffer, ptr, encoded.length).set(encoded);
    const outPtr = ex.lull_run(encoded.length);
    const memory = ex.memory.buffer;
    const len = new DataView(memory).getUint32(outPtr, true);
    const payload = decoder.decode(new Uint8Array(memory, outPtr + 4, len));
    ex.lull_free_result(outPtr);
    return JSON.parse(payload);
  }

  const samples = extractSamples();
  for (const name of ["hello", "classes", "json", "errors", "dungeon"]) {
    check("sample extracted: " + name, typeof samples[name] === "string");
  }

  for (const [name, source] of Object.entries(samples)) {
    const outcome = run(source);
    check(
      "sample runs: " + name,
      outcome.ok === true && typeof outcome.stdout === "string" && outcome.stdout.length > 0,
      JSON.stringify(outcome)
    );
  }

  const hello = run(samples.hello);
  check("hello output", hello.stdout.includes("hello from lull 3"), hello.stdout);
  check("hello result", hello.result === "42", String(hello.result));

  const errors = run(samples.errors);
  check("errors sample trace", errors.stdout.includes("countdown reached zero"), errors.stdout);
  check("errors sample re-catch", errors.stdout.includes("re-caught: RuntimeError"), errors.stdout);

  const failing = run('function inner() { error("boom") }\nfunction outer() { inner() }\nouter()');
  check("runtime error envelope", failing.ok === false && failing.kind === "RuntimeError" && failing.line === 1, JSON.stringify(failing));
  check("runtime error trace", typeof failing.trace === "string" && failing.trace.includes("at inner"), String(failing.trace));

  const syntax = run("var x = ");
  check("syntax error envelope", syntax.ok === false && syntax.kind === "SyntaxError" && syntax.trace === null, JSON.stringify(syntax));

  const loop = run("while true { }");
  check("step limit", loop.ok === false && loop.message.includes("step limit"), JSON.stringify(loop));

  const truncated = run("for i = 0, i < 600, i++ { print(i) }");
  check("output truncation", truncated.ok === true && truncated.truncated === true, JSON.stringify(truncated));

  const input = run('input("name? ")');
  check("input denied", input.ok === false && input.message.includes("input is not available"), JSON.stringify(input));

  const file = run('var fs = import("fs")\nfs.read("x")');
  check("fs denied", file.ok === false && file.kind === "AccessError", JSON.stringify(file));

  const module = run('import("nope")');
  check("user modules denied", module.ok === false && module.kind === "ImportError", JSON.stringify(module));

  const thread = run('var ch = task.channel()\nvar t = task.thread(function(c) { c.send(1) }, ch)\nt.start()');
  check(
    "thread denied without trapping",
    thread.ok === false && thread.message.includes("WebAssembly sandbox"),
    JSON.stringify(thread)
  );

  const stdlib = run(
    'var json = import("json")\nrandom.seed(7)\nprint(math.round(math.sqrt(16)))\nprint(json.stringify([ok = true, n = random.int(1, 6)]))'
  );
  check("stdlib in sandbox", stdlib.ok === true && stdlib.stdout.includes("4"), JSON.stringify(stdlib));

  if (failures > 0) {
    console.error(failures + " playground check(s) failed");
    process.exit(1);
  }
  console.log("all playground checks passed");
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
