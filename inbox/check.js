// Decides whether a text is an export of WhyLag. Anyone can send anything to
// the inbox, so only the exact form that src/export.rs writes is let in.

const PC = new Set(["windows", "cpu", "threads", "memory", "graphics", "battery"]);
const LONGEST = 2000;
const REPORTS = 100;

const time = /^\d{9,11}$/;
const count = /^\d{1,10}$/;
/** One pattern for the whole line, because an export can have thousands. */
const sample = /^sample\t[\d.]+\t[\d.]+\t(\d+(?:\.\d+)?)\t(-?\d+(?:\.\d+)?)(?:\t(?:-|none|\d+(?:\.\d+)?)){4,25}$/;
const isTime = (t) => time.test(t);
const isCount = (t) => count.test(t);

/** The sections in their order: title, most lines, parts per line, check. */
const SECTIONS = [
    ["freezes: time, how, cause, program", 1000, 4, (p) => isTime(p[0]) && (p[1] === "auto" || p[1] === "asked") && p[2] !== ""],
    ["games: time, seconds, degrees, freezes, stutters, name", 400, 6, (p) => isTime(p[0]) && p.slice(1, 5).every(isCount) && p[5] !== ""],
    ["answers: report, what the user said", 1000, 2, (p) => isTime(p[0]) && ["right", "wrong", "missed"].includes(p[1])],
    ["days: day, seconds watched, memory full, cpu full, disk slow", 100, 5, (p) => p.every(isCount)],
    ["names", 1000, 2, (p) => p[0] !== ""],
];

/**
 * Returns null when this is not an export. Otherwise a list of what looks made
 * up. Such files are kept apart instead of refused, because the clock of a PC
 * can be wrong.
 */
export function check(text, now = Date.now() / 1000) {
    // Control characters other than tab and new line.
    if (/[\x00-\x08\x0b-\x1f\x7f]/.test(text) || !text.endsWith("\n")) return null;
    const lines = text.split("\n");
    lines.pop();
    if (lines.some((l) => l.length > LONGEST)) return null;

    let at = 0;
    if (lines[at++] !== "WhyLag export 1") return null;
    if (!/^version\t\d{1,3}(\.\d{1,3}){1,2}$/.test(lines[at++] ?? "")) return null;
    const doubts = new Set();
    const pc = new Map();
    for (; lines[at]; at++) {
        const parts = lines[at].split("\t");
        if (parts.length !== 2 || !PC.has(parts[0]) || at > 20) return null;
        pc.set(parts[0], parts[1]);
    }
    if (!pc.has("windows") || !pc.has("threads")) return null;
    const threads = Number(pc.get("threads"));
    if (!(threads >= 1 && threads <= 1024)) doubts.add("threads");

    const known = (t) => {
        if (t < 1.7e9 || t > now + 2 * 86400) doubts.add("time");
    };
    for (const [i, [title, most, size, good]] of SECTIONS.entries()) {
        if (lines[at++] !== "" || lines[at++] !== `== ${title} ==`) return null;
        const start = at;
        for (; lines[at]; at++) {
            const parts = lines[at].split("\t");
            if (parts.length !== size || at - start >= most || !good(parts)) return null;
            if (i < 3) known(Number(parts[0]));
            if (i === 1 && (Number(parts[1]) > 7 * 86400 || Number(parts[2]) > 130)) doubts.add("games");
            if (i === 3) {
                const [day, watched, ...full] = parts.map(Number);
                known((day + 1) * 86400);
                // A little more than a day, because each reading is rounded.
                if (watched > 90000 || full.some((f) => f > watched + 1)) doubts.add("days");
            }
        }
    }

    for (let reports = 0; at < lines.length; reports++) {
        const title = /^== report (\d{9,11}) ==$/.exec(lines[at + 1] ?? "");
        if (reports >= REPORTS || lines[at] !== "" || !title || lines[at + 2] !== "whylag report 1") return null;
        known(Number(title[1]));
        for (at += 3; lines[at]; at++) {
            const line = lines[at];
            if (line.startsWith("sample\t")) {
                const parts = sample.exec(line);
                if (!parts) return null;
                if (+parts[1] > 101 || +parts[2] < 0 || +parts[2] > 101) doubts.add("samples");
            } else if (!/^[a-z]{2,20}\t/.test(line)) {
                return null;
            }
        }
    }
    return [...doubts];
}
