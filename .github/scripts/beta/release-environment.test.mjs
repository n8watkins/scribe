// Tests for ../release-environment.sh against stand-in API answers.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = join(dirname(fileURLToPath(import.meta.url)), "..", "release-environment.sh");
const OWNER = "n8watkins";
const POLICIES = [
  { name: "main", type: "branch" },
  { name: "v*", type: "tag" },
];

const user = (login) => ({ type: "User", reviewer: { login } });
const team = (slug) => ({ type: "Team", reviewer: { slug, name: slug } });
const rule = (reviewers, preventSelfReview = false) => ({ type: "required_reviewers", prevent_self_review: preventSelfReview, reviewers });
const good = () => ({
  name: "release",
  can_admins_bypass: false,
  protection_rules: [rule([user(OWNER)]), { type: "branch_policy" }],
  deployment_branch_policy: { protected_branches: false, custom_branch_policies: true },
});

function run(environment, policies = POLICIES) {
  const dir = mkdtempSync(join(tmpdir(), "release-env-"));
  writeFileSync(join(dir, "env.json"), JSON.stringify(environment));
  writeFileSync(join(dir, "policies.json"), JSON.stringify({ total_count: policies.length, branch_policies: policies }));
  const result = spawnSync("bash", [script], {
    encoding: "utf8",
    env: {
      ...process.env,
      GITHUB_REPOSITORY: "n8watkins/example",
      OWNER,
      RELEASE_ENV_JSON: join(dir, "env.json"),
      RELEASE_ENV_POLICIES: join(dir, "policies.json"),
    },
  });
  return { status: result.status, out: result.stdout + result.stderr };
}

test("the environment as documented passes", () => {
  const { status, out } = run(good());
  assert.equal(status, 0, out);
});

test("the owner and another user are refused", () => {
  const env = good();
  env.protection_rules[0] = rule([user(OWNER), user("someone-else")]);
  const { status, out } = run(env);
  assert.equal(status, 1);
  assert.match(out, /not exactly n8watkins/);
});

test("the owner and a team are refused", () => {
  const env = good();
  env.protection_rules[0] = rule([user(OWNER), team("maintainers")]);
  assert.equal(run(env).status, 1);
});

test("a team alone is refused", () => {
  const env = good();
  env.protection_rules[0] = rule([team("maintainers")]);
  assert.equal(run(env).status, 1);
});

test("another user alone is refused", () => {
  const env = good();
  env.protection_rules[0] = rule([user("someone-else")]);
  assert.equal(run(env).status, 1);
});

test("two reviewer rules are refused", () => {
  const env = good();
  env.protection_rules.push(rule([user(OWNER)]));
  assert.equal(run(env).status, 1);
});

test("no reviewer rule is refused", () => {
  const env = good();
  env.protection_rules = [{ type: "branch_policy" }];
  assert.equal(run(env).status, 1);
});

test("prevent self-review on is refused with the reason", () => {
  const env = good();
  env.protection_rules[0] = rule([user(OWNER)], true);
  const { status, out } = run(env);
  assert.equal(status, 1);
  assert.match(out, /Prevent self-review/);
});

test("an admin bypass is refused", () => {
  const env = good();
  env.can_admins_bypass = true;
  assert.equal(run(env).status, 1);
});

test("all branches allowed is refused", () => {
  const env = good();
  env.deployment_branch_policy = null;
  assert.equal(run(env).status, 1);
});

test("an extra deployment rule is refused", () => {
  const { status, out } = run(good(), [...POLICIES, { name: "release/*", type: "branch" }]);
  assert.equal(status, 1);
  assert.match(out, /deployment rules are/);
});

test("a missing deployment rule is refused", () => {
  assert.equal(run(good(), POLICIES.slice(0, 1)).status, 1);
});
