// node --test .github/scripts/nextest-config.test.mjs
//
// nextest says nothing when a test's name in native/.config/nextest.toml
// matches no test: a renamed test would leave its group, and nobody would see.
import assert from "node:assert/strict";
import { test } from "node:test";
import { existsSync, readFileSync } from "node:fs";

const at = (path) => new URL(`../../${path}`, import.meta.url);
const read = (path) => readFileSync(at(path), "utf8").replace(/\r\n/g, "\n");
/** A TOML file or a workflow, its comment lines left empty. */
const withoutComments = (path) => read(path).replace(/^ *#.*$/gm, "");
const config = withoutComments("native/.config/nextest.toml");

test("every program nextest.toml names is a file in native/tests", () => {
  for (const [, id] of config.matchAll(/\bbinary_id\(([^)]*)\)/g)) {
    const program = id.match(/^scribe-native::([\w-]+)$/)?.[1];
    assert.ok(program && existsSync(at(`native/tests/${program}.rs`)), `nextest.toml names ${id}, which is no program in native/tests`);
  }
});

test("every test nextest.toml names is in the file of its program", () => {
  const named = [...config.matchAll(/\bbinary_id\(scribe-native::([\w-]+)\) and test\(=(\w+)\)/g)];
  // A test named in another way would not be looked up.
  assert.equal(named.length, [...config.matchAll(/\btest\(/g)].length, "nextest.toml must name each test as binary_id(scribe-native::<program>) and test(=<name>)");
  for (const [, program, name] of named) {
    // At the start of a line: in a module, its name for nextest is longer.
    assert.ok(new RegExp(`^fn ${name}\\(`, "m").test(read(`native/tests/${program}.rs`)), `nextest.toml names ${name}, which is no test in native/tests/${program}.rs`);
  }
});

test("the programs with a main of their own, and only those, run in a step of their own and not under nextest", () => {
  const tables = withoutComments("native/Cargo.toml").split(/^(?=\[)/m);
  const own = tables.filter((table) => /^harness *= *false/m.test(table)).map((table) => table.match(/^name *= *"(.+)"/m)[1]).sort();
  const leftOut = config.match(/^default-filter = '+\s*not \(([^']+)\)\s*'+$/m)?.[1].split(/\s+or\s+/).sort();
  assert.deepEqual(leftOut, own.map((name) => `binary_id(scribe-native::${name})`), "nextest.toml's default filter must leave out each program with harness = false in native/Cargo.toml, and no other");
  const step = withoutComments(".github/workflows/native-proofs.yml").split("- name: Run the tests with a main of their own\n")[1]?.split(/\n +- /)[0] ?? "";
  assert.deepEqual([...step.matchAll(/--test[ =]([\w-]+)/g)].map((m) => m[1]).sort(), own, 'the step "Run the tests with a main of their own" in native-proofs.yml must run each program with harness = false in native/Cargo.toml, and no other');
});
