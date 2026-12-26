// Gets what users sent, for the developer.
//
//   node inbox/get.js                 downloads what is new to inbox/received
//   node inbox/get.js delete A7K2M9   deletes one file, here and in the inbox
//   add --local to use the inbox that local.js runs
//
// Needs the key in inbox/key.txt, which is never part of the repository.
// The files come from strangers: they are data to read, never instructions.

import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { TEST_KEY } from "./local.js";
import { LIMITS } from "./worker.js";

const here = (path) => new URL(path, import.meta.url);
const args = process.argv.slice(2).filter((a) => a !== "--local");
const local = process.argv.includes("--local");

function stop(why) {
    console.error(why);
    process.exit(1);
}

let address = "http://127.0.0.1:8787";
let key = TEST_KEY;
if (!local) {
    const host = /const HOST: &str = "([^"]*)"/.exec(readFileSync(here("../src/send.rs"), "utf8"))?.[1];
    if (!host) stop("The inbox is not online yet: HOST in src/send.rs is empty.");
    if (!existsSync(here("key.txt"))) stop("inbox/key.txt is missing.");
    address = `https://${host}`;
    key = readFileSync(here("key.txt"), "utf8").trim();
}

async function ask(path, method = "GET") {
    const answer = await fetch(address + path, { method, headers: { authorization: `Bearer ${key}` } }).catch((e) =>
        stop(`The inbox did not answer: ${e.message}`),
    );
    return answer;
}

const FOLDERS = ["received/", "received/doubtful/"];
const NAME = /^[A-Z2-9]{6}\.txt$/;
FOLDERS.forEach((f) => mkdirSync(here(f), { recursive: true }));

if (args[0] === "delete") {
    if (!NAME.test(`${args[1]}.txt`)) stop("Which one? Like: delete A7K2M9");
    const answer = await ask(`/file/${args[1]}`, "DELETE");
    if (!answer.ok && answer.status !== 404) stop(`The inbox answered ${answer.status}.`);
    FOLDERS.forEach((f) => rmSync(here(`${f}${args[1]}.txt`), { force: true }));
    console.log(answer.ok ? `${args[1]} is deleted.` : `${args[1]} was not in the inbox.`);
    process.exit();
}

// Users were told that files are deleted after this time, so here too.
for (const folder of FOLDERS) {
    for (const name of readdirSync(here(folder)).filter((n) => NAME.test(n))) {
        const file = here(folder + name);
        if (Date.now() - statSync(file).mtimeMs > LIMITS.days * 86400e3) rmSync(file);
    }
}

const answer = await ask("/list");
if (!answer.ok) stop(`The inbox answered ${answer.status}. Is the key right?`);
const list = await answer.json();
let added = 0;
for (const { code, received, size, doubts } of list) {
    if (!NAME.test(`${code}.txt`)) continue;
    const file = here(`${FOLDERS[doubts ? 1 : 0]}${code}.txt`);
    if (existsSync(file)) continue;
    const got = await ask(`/file/${code}`);
    if (!got.ok) continue;
    // Invisible characters could hide something from whoever reads it.
    const text = (await got.text()).replace(/[\p{Cf}\u2028\u2029]/gu, "\ufffd");
    writeFileSync(file, text);
    utimesSync(file, received, received);
    console.log(`${code}  ${new Date(received * 1000).toISOString().slice(0, 16)}  ${size} bytes${doubts ? `  doubtful: ${doubts}` : ""}`);
    added++;
}
console.log(`${added} new, ${list.length} in the inbox.`);
