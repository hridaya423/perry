const s = require("net").connect(47811, "127.0.0.1", () => s.write(process.argv.slice(2).join(" ") + "\n"));
let out = ""; s.on("data", d => out += d); s.on("end", () => process.stdout.write(out)); s.on("error", e => { console.log("ctl error " + e.message); process.exit(1); });
