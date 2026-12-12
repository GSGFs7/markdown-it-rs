import fs from "node:fs";
import MarkdownIt from "markdown-it";
import { Marked } from "marked";

const [engine, warmup, samples, ...paths] = process.argv.slice(2);
const inputs = paths.map(path => fs.readFileSync(path, "utf8"));
const parser = engine === "marked" ? new Marked({ gfm: false }) : new MarkdownIt("commonmark");
const render = engine === "marked" ? s => parser.parse(s) : s => parser.render(s);

for (const [i, input] of inputs.entries()) {
  const html = render(input);
  if (!html || html !== render(input)) throw Error("Unstable output for " + paths[i]);
  fs.writeFileSync(i + ".html", html);
}

let sink = 0;
function pass() {
  for (const input of inputs) sink += render(input).length;
}
const warmupNs = BigInt(warmup) * 1_000_000n;
const sampleNs = 30_000_000n;
const start = process.hrtime.bigint();
while (process.hrtime.bigint() - start < warmupNs) pass();
const times = [];
for (let i = 0; i < Number(samples); i++) {
  const t = process.hrtime.bigint();
  let count = 0n, elapsed;
  do {
    pass();
    count++;
    elapsed = process.hrtime.bigint() - t;
  } while (elapsed < sampleNs);
  times.push(Number(elapsed / count));
}
if (!sink) throw Error("Empty output");
console.log(JSON.stringify(times));
