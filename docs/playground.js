// lull browser playground: loads the wasm-compiled lull-core runtime and runs
// source code inside a sandboxed Host (no input, fs, clock, or threads).
(function () {
  "use strict";

  var WASM_URL = "assets/lull-playground.wasm";
  var STORAGE_CODE = "lull-playground-code";
  var STORAGE_SAMPLE = "lull-playground-sample";

  var SAMPLES = {
    hello: String.raw`# Welcome to the lull playground!
# Press Run (or Ctrl+Enter) to execute this program.

for i = 1, i <= 3, i++ {
    print("hello from lull {i}")
}

var plan = ["learn", "build", "share"]
plan.reverse()
print("plan: " + plan.join(" -> "))

return 6 * 7
`,
    classes: String.raw`val Hero = class {
    public var name: String = "Ada"
    public var hp: Number = 10
    public var maxHp: Number = 10

    public function init(name: String, hp: Number) {
        self.name = name
        self.hp = hp
        self.maxHp = hp
    }

    public function isAlive(): Boolean {
        return self.hp > 0
    }

    public function hit(amount: Number) {
        self.hp = math.clamp(self.hp - amount, 0, self.maxHp)
    }
}

random.seed(7)
var hero = Hero("Ada", 10)
for turn = 1, turn <= 4, turn++ {
    var damage = random.int(1, 3)
    hero.hit(damage)
    print("turn {turn}: -{damage} HP -> {hero.hp}")
    if not hero.isAlive() { break }
}

print(hero.isAlive() ? hero.name + " survived" : hero.name + " fell")
print("maxHp requested: " + toString(math.max(hero.maxHp, 8, 12)))
`,
    json: String.raw`var json = import("json")

var raw = "\{\"name\":\"Ada\",\"hp\":10,\"items\":[\"sword\",\"potion\"],\"note\":null\}"
var doc = json.parse(raw)
print("name = " + doc.name + ", hp = " + toString(doc.hp))
print("items = " + doc.items.join(", "))
print("note = " + toString(doc.note))

doc.hp = math.clamp(doc.hp - 3, 0, 10)
doc.items.push("key")
doc.items.sort()
print(json.stringify(doc, 2))

try {
    json.parse("not json")
} catch err {
    print("parse error: {err.kind} -> {err.message}")
}
`,
    errors: String.raw`function inner(n: Number) {
    if n <= 0 {
        error("countdown reached zero")
    }
    return n
}

function outer(n: Number) {
    return inner(n - 1)
}

try {
    outer(1)
} catch err {
    print("{err.kind}: {err.message} (line {err.line})")
    print(err.trace)
}

# A non-matching typed catch rethrows and keeps the original trace.
try {
    try {
        error("still here")
    } catch err: TypeError {
        print("wrong clause")
    }
} catch err {
    print("re-caught: {err.kind} -> {err.message}")
}
`,
    dungeon: String.raw`random.seed(2025)

var rooms = ["Mossy Hall", "Cracked Vault", "Ember Pit"]
var danger = [1, 2, 4]

# break loop leaves the for loop even from inside a switch.
var chosen = 0
for i = 0, i < rooms.len(), i++ {
    switch {
        case danger.(i) <= 2 {
            chosen = i
            print("Chosen: " + rooms.(i))
            break loop
        }
        default {
            print("Too risky: " + rooms.(i))
        }
    }
}

var hp = 10
var sack = []
for turn = 1, turn <= 3, turn++ {
    if hp <= 0 { break }
    var hit = random.int(1, danger.(chosen))
    hp = math.clamp(hp - hit, 0, 10)
    # break switch leaves only the switch; the for loop continues.
    switch {
        case hp <= 0 {
            print("turn {turn}: fallen")
            break switch
        }
        default {
            print("turn {turn}: -{hit} HP -> {hp}")
        }
    }
    if hp > 0 {
        sack.push(random.pick(["moss", "coin", "gem"]))
    }
}

sack.sort()
print(hp > 0 ? "survived with " + sack.join(", ") : "did not survive")
print("loot count = " + toString(sack.len()))
`,
  };

  var editor = document.getElementById("codeEditor");
  var output = document.getElementById("output");
  var runButton = document.getElementById("runButton");
  var clearButton = document.getElementById("clearButton");
  var sampleSelect = document.getElementById("sampleSelect");
  var statusEl = document.getElementById("status");
  var runMeta = document.getElementById("runMeta");

  var runtime = null;
  var decoder = new TextDecoder();
  var encoder = new TextEncoder();
  var running = false;

  function setStatus(text, kind) {
    statusEl.textContent = text;
    statusEl.classList.remove("is-error", "is-ready");
    if (kind === "error") statusEl.classList.add("is-error");
    if (kind === "ready") statusEl.classList.add("is-ready");
  }

  function saveEditor() {
    try {
      localStorage.setItem(STORAGE_CODE, editor.value);
    } catch (err) {
      // Storage may be unavailable (private browsing); ignore.
    }
  }

  function loadStored(key) {
    try {
      return localStorage.getItem(key);
    } catch (err) {
      return null;
    }
  }

  function store(key, value) {
    try {
      localStorage.setItem(key, value);
    } catch (err) {
      // Ignore storage failures.
    }
  }

  function applySample(key) {
    var sample = SAMPLES[key] || SAMPLES.hello;
    editor.value = sample;
    saveEditor();
  }

  function appendLine(text, className) {
    var span = document.createElement("span");
    span.className = "pg-out-line" + (className ? " " + className : "");
    span.textContent = text;
    output.appendChild(span);
  }

  function clearOutput() {
    output.textContent = "";
    runMeta.textContent = "";
  }

  function showOutcome(outcome, elapsedMs) {
    clearOutput();

    if (outcome.stdout) {
      var lines = outcome.stdout.split("\n");
      for (var i = 0; i < lines.length; i++) {
        appendLine(lines[i]);
      }
    }
    if (outcome.truncated) {
      appendLine("… output truncated (500 lines / 64 KB max)", "pg-out-muted");
    }

    if (!outcome.ok) {
      var errorLine = outcome.kind + ": " + outcome.message;
      if (outcome.line !== null && outcome.line !== undefined) {
        errorLine += " (line " + outcome.line + ")";
      }
      appendLine(errorLine, "pg-out-error");
      if (outcome.trace) {
        var traceLines = outcome.trace.split("\n");
        for (var j = 0; j < traceLines.length; j++) {
          appendLine(traceLines[j], "pg-out-trace");
        }
      }
    } else if (outcome.result !== "nil") {
      appendLine("=> " + outcome.result, "pg-out-result");
    } else if (!outcome.stdout && !outcome.truncated) {
      appendLine("(no output)", "pg-out-muted");
    }

    runMeta.textContent = elapsedMs.toFixed(1) + " ms";
  }

  function runProgram() {
    if (!runtime || running) return;
    var source = editor.value;
    var bytes = encoder.encode(source);
    if (bytes.length > runtime.lull_input_capacity()) {
      clearOutput();
      appendLine(
        "Program is too large for the playground (max " +
          Math.round(runtime.lull_input_capacity() / 1024) +
          " KB of source).",
        "pg-out-error"
      );
      return;
    }

    running = true;
    runButton.disabled = true;
    setStatus("Running…");

    // Yield one frame so the "Running…" state paints before the synchronous
    // WebAssembly call; the step limit keeps the wait bounded.
    window.requestAnimationFrame(function () {
      window.setTimeout(function () {
        var started = performance.now();
        try {
          var inputPtr = runtime.lull_input_ptr();
          new Uint8Array(runtime.memory.buffer, inputPtr, bytes.length).set(bytes);
          var outPtr = runtime.lull_run(bytes.length);
          // Memory can grow during lull_run; always re-read the buffer.
          var memory = runtime.memory.buffer;
          var pointerView = new DataView(memory);
          var payloadLen = pointerView.getUint32(outPtr, true);
          var payload = decoder.decode(new Uint8Array(memory, outPtr + 4, payloadLen));
          runtime.lull_free_result(outPtr);
          var outcome = JSON.parse(payload);
          var elapsed = performance.now() - started;
          showOutcome(outcome, elapsed);
          setStatus("Ready", "ready");
        } catch (err) {
          clearOutput();
          appendLine("Playground runtime error: " + err.message, "pg-out-error");
          setStatus("Runtime error", "error");
        } finally {
          running = false;
          runButton.disabled = false;
          editor.focus();
        }
      }, 0);
    });
  }

  editor.addEventListener("input", saveEditor);

  editor.addEventListener("keydown", function (event) {
    if (event.key === "Tab") {
      event.preventDefault();
      var start = editor.selectionStart;
      var end = editor.selectionEnd;
      var value = editor.value;
      editor.value = value.slice(0, start) + "  " + value.slice(end);
      editor.selectionStart = editor.selectionEnd = start + 2;
      saveEditor();
      return;
    }
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      runProgram();
    }
  });

  runButton.addEventListener("click", runProgram);

  clearButton.addEventListener("click", function () {
    clearOutput();
    editor.focus();
  });

  sampleSelect.addEventListener("change", function () {
    applySample(sampleSelect.value);
    store(STORAGE_SAMPLE, sampleSelect.value);
    clearOutput();
    editor.focus();
  });

  // Restore last session, or start from the default sample.
  var storedSample = loadStored(STORAGE_SAMPLE);
  if (storedSample && SAMPLES[storedSample]) {
    sampleSelect.value = storedSample;
  }
  var storedCode = loadStored(STORAGE_CODE);
  if (storedCode) {
    editor.value = storedCode;
  } else {
    applySample(sampleSelect.value);
  }

  fetch(WASM_URL)
    .then(function (response) {
      if (!response.ok) {
        throw new Error("HTTP " + response.status + " while loading " + WASM_URL);
      }
      return response.arrayBuffer();
    })
    .then(function (buffer) {
      return WebAssembly.instantiate(buffer, {});
    })
    .then(function (result) {
      runtime = result.instance.exports;
      runButton.disabled = false;
      setStatus("WebAssembly runtime ready — lull 0.5.0", "ready");
    })
    .catch(function (err) {
      setStatus(
        "Could not load the WebAssembly runtime (" +
          err.message +
          "). Serve this site over HTTP(S) rather than opening the file directly.",
        "error"
      );
    });
})();
