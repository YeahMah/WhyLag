// The inbox for exports that users send from Settings. Runs on Cloudflare
// Workers with a D1 database. Anyone can send, only the developer can read.
//
//   POST   /send         a file, answers with its number
//   GET    /list         needs the key
//   GET    /file/<code>  needs the key
//   DELETE /file/<code>  needs the key

import { check } from "./check.js";

export const LIMITS = {
    size: 1 << 20, // bytes of one file
    sender: 5, // files a day from one internet address
    all: 200, // files a day from everyone
    stored: 300 << 20, // bytes of all files together
    days: 90, // until a file is deleted
};
const DAY = 86400;
/** Without letters and digits that look alike. */
const LETTERS = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const CODE = /^\/file\/([A-Z2-9]{6})$/;

const say = (status, text) =>
    new Response(text, {
        status,
        headers: { "content-type": "text/plain; charset=utf-8", "x-content-type-options": "nosniff", "cache-control": "no-store" },
    });

const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, "0")).join("");
const bytes = (text) => new TextEncoder().encode(text);
const sha256 = async (data) => hex(await crypto.subtle.digest("SHA-256", data));

/** Who sends, as a hash that nobody can turn back and that is another one tomorrow. */
async function sender(request, env, day) {
    const address = request.headers.get("cf-connecting-ip") ?? "unknown";
    const key = await crypto.subtle.importKey("raw", bytes(env.KEY), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
    return hex(await crypto.subtle.sign("HMAC", key, bytes(`${day} ${network(address)}`))).slice(0, 32);
}

/** One home has a huge number of IPv6 addresses that share the first half. */
export function network(address) {
    if (!address.includes(":")) return address;
    const [before, after] = address.split("::");
    const first = before ? before.split(":") : [];
    if (after !== undefined) {
        const last = after ? after.split(":") : [];
        while (first.length + last.length < 8) first.push("0");
        first.push(...last);
    }
    return first.slice(0, 4).map((p) => parseInt(p, 16).toString(16)).join(":");
}

/** The body, or null as soon as it is too large, whatever its header claims. */
async function read(request) {
    if (!request.body) return new Uint8Array();
    const parts = [];
    let size = 0;
    for await (const part of request.body) {
        size += part.length;
        if (size > LIMITS.size) return null;
        parts.push(part);
    }
    const all = new Uint8Array(size);
    let at = 0;
    for (const part of parts) {
        all.set(part, at);
        at += part.length;
    }
    return all;
}

function newCode() {
    let code = "";
    while (code.length < 6) {
        const [byte] = crypto.getRandomValues(new Uint8Array(1));
        // The rest would make the first letters more likely.
        if (byte < 248) code += LETTERS[byte % LETTERS.length];
    }
    return code;
}

async function send(request, env) {
    if (env.OPEN === "no") return say(503, "closed");
    if (Number(request.headers.get("content-length") ?? 0) > LIMITS.size) return say(413, "too large");
    const data = await read(request);
    if (!data) return say(413, "too large");
    let text;
    try {
        text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(data);
    } catch {
        return say(400, "not an export");
    }
    const doubts = check(text);
    if (!doubts) return say(400, "not an export");

    // The same file again gets the same number and takes no room.
    const hash = await sha256(data);
    const same = () => env.DB.prepare("SELECT code FROM files WHERE hash = ?").bind(hash).first("code");
    const before = await same();
    if (before) return say(200, before);

    const now = Math.floor(Date.now() / 1000);
    const day = Math.floor(now / DAY);
    const who = await sender(request, env, day);
    // Looking first costs nothing, so someone over the limit causes no writes.
    const { results } = await env.DB.prepare("SELECT who, n FROM counts WHERE day = ? AND who IN (?, 'all')").bind(day, who).all();
    const used = Object.fromEntries(results.map((r) => [r.who, r.n]));
    if ((used[who] ?? 0) >= LIMITS.sender) return say(429, "too many today");
    if ((used.all ?? 0) >= LIMITS.all) return say(503, "full today");
    const stored = await env.DB.prepare("SELECT COALESCE(SUM(size), 0) AS size FROM files").first("size");
    if (stored + data.length > LIMITS.stored) return say(503, "full");

    // Counted in one step, so many at the same moment cannot slip through.
    const add = "INSERT INTO counts (day, who, n) VALUES (?, ?, 1) ON CONFLICT (day, who) DO UPDATE SET n = n + 1 RETURNING n";
    const one = await env.DB.prepare(add).bind(day, who).first("n");
    if (one > LIMITS.sender) return say(429, "too many today");
    const all = await env.DB.prepare(add).bind(day, "all").first("n");
    if (all > LIMITS.all) return say(503, "full today");

    for (let tries = 0; tries < 5; tries++) {
        const code = newCode();
        const done = await env.DB.prepare("INSERT OR IGNORE INTO files (code, received, size, hash, doubts, body) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(code, now, data.length, hash, doubts.join(" "), text)
            .run();
        if (done.meta.changes > 0) return say(201, code);
        const other = await same();
        if (other) return say(200, other);
    }
    return say(503, "try again");
}

async function allowed(request, env) {
    const given = (request.headers.get("authorization") ?? "").replace(/^Bearer /, "");
    // Comparing hashes tells nothing about how much of the key was right.
    return (await sha256(bytes(given))) === (await sha256(bytes(env.KEY)));
}

async function clean(env) {
    const now = Math.floor(Date.now() / 1000);
    await env.DB.prepare("DELETE FROM files WHERE received < ?").bind(now - LIMITS.days * DAY).run();
    await env.DB.prepare("DELETE FROM counts WHERE day < ?").bind(Math.floor(now / DAY)).run();
}

export default {
    async fetch(request, env) {
        const path = new URL(request.url).pathname;
        // Without a real key nothing works, instead of everything being open.
        if ((env.KEY ?? "").length < 32) return say(500, "not set up");
        try {
            if (path === "/send" && request.method === "POST") return await send(request, env);
            if (!(await allowed(request, env))) return say(404, "nothing here");
            if (path === "/list" && request.method === "GET") {
                const list = await env.DB.prepare("SELECT code, received, size, doubts FROM files ORDER BY received").all();
                return Response.json(list.results);
            }
            const code = CODE.exec(path)?.[1];
            if (code && request.method === "GET") {
                const body = await env.DB.prepare("SELECT body FROM files WHERE code = ?").bind(code).first("body");
                return body === null ? say(404, "nothing here") : say(200, body);
            }
            if (code && request.method === "DELETE") {
                const done = await env.DB.prepare("DELETE FROM files WHERE code = ?").bind(code).run();
                return done.meta.changes > 0 ? say(200, "deleted") : say(404, "nothing here");
            }
            return say(404, "nothing here");
        } catch (e) {
            console.error(e.message);
            return say(503, "try again");
        }
    },

    /** Runs once a day. */
    async scheduled(_event, env) {
        await clean(env);
    },
};
