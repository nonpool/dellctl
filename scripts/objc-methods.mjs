// Resolve otool's relative Objective-C method names through its selector table.
import fs from "node:fs";
const text = fs.readFileSync(process.argv[2], "utf8");
const tail = text.split("Contents of (__DATA,__objc_selrefs) section\n")[1];
const selectors = new Map();
let index = 0;
for (const line of tail.split("\n")) {
  const match = line.match(/^\s+0x[0-9a-f]+ (.+)$/);
  if (!match) break;
  selectors.set(0x10074a780 + index++ * 8, match[1]);
}
let owner = "", name = "", types = "";
const methods = [];
for (const line of text.split("\n")) {
  let match;
  if ((match = line.match(/^        name\s+0x[0-9a-f]+ (\S+)$/))) owner = match[1];
  if ((match = line.match(/^\s+name\s+0x[0-9a-f]+ \(0x([0-9a-f]+)\)$/))) {
    name = selectors.get(parseInt(match[1], 16));
  }
  if ((match = line.match(/^\s+types\s+.*\) (.+)$/))) types = match[1];
  if ((match = line.match(/^\s+imp\s+.*\(0x([0-9a-f]+)\)$/)) && name) {
    methods.push({ owner, name, types, address: `0x${match[1]}` });
  }
}
console.log(JSON.stringify(methods, null, 2));
