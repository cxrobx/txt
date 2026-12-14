// Positions in a textarea and ProseMirror text nodes both count UTF-16 units.
export function matches(text, query, exact, offset = 0) {
  if (!query) return [];
  const escaped = query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const pattern = new RegExp(escaped, exact ? 'gu' : 'giu');
  return Array.from(text.matchAll(pattern), m => ({ from: offset + m.index, to: offset + m.index + m[0].length }));
}

export function richMatches(doc, query, exact) {
  const ranges = [];
  doc.descendants((node, pos) => {
    if (!node.isTextblock) return;
    // A single placeholder for every non-text leaf keeps positions aligned.
    const text = node.textBetween(0, node.content.size, '', '\uFFFC');
    for (const hit of matches(text, query, exact, pos + 1)) ranges.push(hit);
    return false;
  });
  return ranges;
}

export function replaceRanges(text, ranges, replacement) {
  let start = 0;
  const pieces = [];
  for (const { from, to } of ranges) {
    pieces.push(text.slice(start, from), replacement);
    start = to;
  }
  return pieces.join('') + text.slice(start);
}
