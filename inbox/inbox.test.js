import assert from "node:assert/strict";
import { test } from "node:test";
import { check } from "./check.js";
import { TEST_KEY, database } from "./local.js";
import worker, { LIMITS, network } from "./worker.js";

const now = Math.floor(Date.now() / 1000);
const today = Math.floor(now / 86400);

function report(time) {
    const samples = Array.from({ length: 60 }, (_, i) => `sample\t${i}.00\t1.00\t61.5\t38.0\t87.0\t-\tnone\t0\t71.0\t3\n`);
    return `\n== report ${time} ==\nwhylag report 1\nverdict\tHigh\tmy game.exe\ncause\tCPU\nclosed\t1\nlasted\t8.0\ntop\tcpu\t55.5\tmy game.exe\n${samples.join("")}`;
}

function example({ watched = 2403, cpu = 0, reports = 1, time = now } = {}) {
    return `WhyLag export 1
version\t1.7
windows\t26H2, build 26300
cpu\tSome processor
threads\t12
memory\t7.7 GB
graphics\tSome graphics, driver 1.2
battery\tno

== freezes: time, how, cause, program ==
${time}\tauto\tCPU\tmy game.exe
${time}\tasked\tunknown\t

== games: time, seconds, degrees, freezes, stutters, name ==
${time}\t3600\t71\t1\t0\tmy game.exe

== answers: report, what the user said ==
${time}\twrong

== days: day, seconds watched, memory full, cpu full, disk slow ==
${today}\t${watched}\t0\t${cpu}\t0

== names ==
my game.exe\tلعبتي
${Array.from({ length: reports }, (_, i) => report(time - i * 100)).join("")}`;
}

const inbox = (more) => ({ DB: database(), KEY: TEST_KEY, OPEN: "yes", ...more });

function ask(env, method, path, { body, from = "1.2.3.4", key } = {}) {
    const headers = { "cf-connecting-ip": from };
    if (key) headers.authorization = `Bearer ${key}`;
    return worker.fetch(new Request(`https://inbox.test${path}`, { method, headers, body }), env);
}
const send = (env, body, from) => ask(env, "POST", "/send", { body, from });
/** Another file each time. */
const other = (i) => example({ watched: 1000 + i });

test("a real export arrives and only the key can read it", async () => {
    const env = inbox();
    const answer = await send(env, example());
    assert.equal(answer.status, 201);
    const code = await answer.text();
    assert.match(code, /^[A-Z2-9]{6}$/);
    for (const key of [undefined, "wrong", `${TEST_KEY}x`]) {
        assert.equal((await ask(env, "GET", "/list", { key })).status, 404);
        assert.equal((await ask(env, "GET", `/file/${code}`, { key })).status, 404);
        assert.equal((await ask(env, "DELETE", `/file/${code}`, { key })).status, 404);
    }
    const list = await (await ask(env, "GET", "/list", { key: TEST_KEY })).json();
    assert.deepEqual(list.map((f) => [f.code, f.doubts]), [[code, ""]]);
    assert.equal(await (await ask(env, "GET", `/file/${code}`, { key: TEST_KEY })).text(), example());
    assert.equal((await ask(env, "DELETE", `/file/${code}`, { key: TEST_KEY })).status, 200);
    assert.equal((await ask(env, "GET", `/file/${code}`, { key: TEST_KEY })).status, 404);
});

test("anything that is not an export is refused", async () => {
    const env = inbox();
    const good = example();
    const bad = [
        "", "hello", "<html></html>", good + "more", good.replace("export 1", "export 2"),
        good.replace("threads\t12", "threads\t12\nnote\tbuy this"), good.replace("wrong", "maybe"),
        good.replace("my game.exe\n", "my game.exe\0\n"), good.replace("61.5", "abc"),
        good.replace("2403", "many"), good.replace("== names ==", "== other ==\nx\ty\n\n== names =="),
        good.replace("CPU\n", `${"x".repeat(3000)}\n`), example({ reports: 101 }), new Uint8Array([0xff, 0xfe, 0x00]),
    ];
    for (const [i, text] of bad.entries()) assert.equal((await send(env, text)).status, 400, `number ${i}`);
    assert.equal((await send(env, "x".repeat(LIMITS.size + 1))).status, 413);
    assert.deepEqual(await (await ask(env, "GET", "/list", { key: TEST_KEY })).json(), []);
});

test("impossible numbers are marked", () => {
    assert.deepEqual(check(example()), []);
    assert.deepEqual(check(example({ watched: 999999 })), ["days"]);
    assert.deepEqual(check(example({ cpu: 5000 })), ["days"]);
    assert.deepEqual(check(example({ time: now + 1e7 })), ["time"]);
    assert.deepEqual(check(example().replaceAll("\t61.5", "\t900")), ["samples"]);
});

test("the same file twice is kept once", async () => {
    const env = inbox();
    const codes = [];
    for (let i = 0; i < 10; i++) codes.push(await (await send(env, example())).text());
    assert.equal(new Set(codes).size, 1);
});

test("one sender cannot fill the inbox, also not all at once", async () => {
    const env = inbox();
    const all = await Promise.all(Array.from({ length: 30 }, (_, i) => send(env, other(i))));
    assert.equal(all.filter((a) => a.status === 201).length, LIMITS.sender);
    assert.equal(all.filter((a) => a.status === 429).length, 30 - LIMITS.sender);
    assert.equal((await send(env, other(99), "5.6.7.8")).status, 201);
});

test("many senders together stop at the limit of the day", async () => {
    const env = inbox();
    let taken = 0;
    for (let i = 0; i < LIMITS.all + 20; i++) taken += (await send(env, other(i), `10.0.${i >> 8}.${i & 255}`)).status === 201;
    assert.equal(taken, LIMITS.all);
});

test("one home with many IPv6 addresses is one sender", () => {
    assert.equal(network("2001:db8:1:2:aaaa::1"), network("2001:0db8:1:2:3:4:5:6"));
    assert.equal(network("2001:db8::1"), "2001:db8:0:0");
    assert.notEqual(network("2001:db8:1:2::1"), network("2001:db8:1:3::1"));
    assert.equal(network("1.2.3.4"), "1.2.3.4");
});

test("no internet address is stored", async () => {
    const env = inbox();
    await send(env, example(), "203.0.113.77");
    const { results } = await env.DB.prepare("SELECT who FROM counts").all();
    assert.equal(results.length, 2);
    assert.ok(!JSON.stringify(results).includes("203.0"));
});

test("it can be closed, and is closed without a key", async () => {
    assert.equal((await send(inbox({ OPEN: "no" }), example())).status, 503);
    for (const KEY of [undefined, "", "short"]) {
        const env = inbox({ KEY });
        assert.equal((await send(env, example())).status, 500);
        assert.equal((await ask(env, "GET", "/list", { key: KEY })).status, 500);
    }
});

test("old files are deleted, newer ones stay", async () => {
    const env = inbox();
    await send(env, other(1));
    await env.DB.prepare("UPDATE files SET received = ?").bind(now - (LIMITS.days + 1) * 86400).run();
    await send(env, other(2));
    await worker.scheduled({}, env);
    assert.equal((await (await ask(env, "GET", "/list", { key: TEST_KEY })).json()).length, 1);
});

test("the largest export is checked quickly", (t) => {
    const text = example({ reports: 100 });
    check(text);
    const start = performance.now();
    for (let i = 0; i < 20; i++) assert.deepEqual(check(text), []);
    t.diagnostic(`${text.length} bytes: ${((performance.now() - start) / 20).toFixed(1)} ms`);
});
