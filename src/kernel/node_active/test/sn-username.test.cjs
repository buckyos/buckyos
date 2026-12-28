const assert = require("node:assert/strict");
const { test } = require("node:test");
const { fakeClock, load } = require("./load.cjs");

const shared = "../../frame/desktop/src/shared/snUsername.ts";
const available = async (name) => ({ valid: true, reason: "ok", message: "", normalized_name: name });

test("registration checks the actual text before asking SN", async () => {
  const { snUsernameField } = await load(shared);
  for (const [name, issue] of [
    ["", "format_hint"], ["MiXed-7", "lowercase"], ["1abcdef", "start"], ["-abcdef", "start"],
    ["abcdef-", "end"], ["abc.def", "characters"], ["abc_def", "characters"], [" abcdefg ", "characters"],
    ["你好abcde", "characters"],
  ]) {
    const field = snUsernameField(name, null);
    assert.equal(field.status, issue, name);
    assert.equal(field.checking, false, name);
    assert.equal(field.invalid, name !== "", name);
  }
  for (const name of ["x-man77", "a--bc12"]) {
    assert.equal(snUsernameField(name, null).status, "checking");
  }
});

test("SN alone decides availability regardless of name length", async () => {
  const { snUsernameField, checkRegistrationUsername, snUsernameRejection } = await load(shared);
  for (const name of ["a", "x-man", "a".repeat(64)]) {
    assert.equal(snUsernameField(name, null).status, "checking");
    assert.equal(await checkRegistrationUsername(name, available), "ok");
    const denied = await checkRegistrationUsername(name, async () => ({ valid: false, reason: "invalid_username" }));
    assert.equal(denied, "unavailable");
  }
  assert.equal(snUsernameRejection("invalid_username", "username is reserved by server"), "reserved");
  assert.equal(snUsernameRejection("already_exists", ""), "taken");
  assert.equal(snUsernameRejection("username_already_exists", ""), "taken");
  assert.equal(snUsernameRejection("bns_name_already_exists", ""), "bns_taken");
  assert.equal(snUsernameRejection("invalid_email", ""), null);
});

test("a changed name cancels pending checks and ignores late responses", async () => {
  const clock = fakeClock();
  const { scheduleSnUsernameCheck } = await load(shared, {
    globals: { setTimeout: clock.timers.set, clearTimeout: clock.timers.clear },
  });
  const replies = [];
  const apply = ({ name, result }) => replies.push([name, result]);
  const cancel = scheduleSnUsernameCheck("abcdefg", 350, available, apply);
  cancel();
  let finish;
  const slow = new Promise((resolve) => { finish = resolve; });
  const ignore = scheduleSnUsernameCheck("oldname", 350, () => slow, apply);
  await clock.advance(350);
  ignore();
  scheduleSnUsernameCheck("x-man", 350, async () => ({ valid: false, reason: "invalid_username" }), apply);
  await clock.advance(350);
  finish(await available("oldname"));
  await clock.settle();
  assert.deepEqual(replies, [["x-man", "unavailable"]]);
});
