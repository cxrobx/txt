export const collections = ['All', 'Pinned', 'Today', 'Yesterday', 'This Week', 'Untitled'];

export function collectionFilter(collection, pins, now = new Date()) {
  if (collection === 'All') return () => true;
  if (collection === 'Pinned') {
    const ids = new Set(pins);
    return note => ids.has(note.id);
  }
  if (collection === 'Untitled') return note => /^untitled(?:\s+\d+)?$/i.test(note.title.trim());
  const day = new Date(now);
  day.setHours(0, 0, 0, 0);
  const today = day.getTime();
  if (collection === 'Yesterday') day.setDate(day.getDate() - 1);
  if (collection === 'This Week') {
    const locale = new Intl.Locale(new Intl.DateTimeFormat().resolvedOptions().locale);
    const first = locale.getWeekInfo?.().firstDay ?? locale.weekInfo?.firstDay ?? 1;
    day.setDate(day.getDate() - (day.getDay() - first + 7) % 7);
  }
  const start = day.getTime(), end = collection === 'Yesterday' ? today : now.getTime() + 1;
  return note => note.modified >= start && note.modified < end;
}

export function selectRows(rows, selected, anchor, index, range) {
  const id = rows[index].note.id;
  const start = rows.findIndex(r => r.note?.id === anchor);
  if (range && start >= 0) {
    return rows.slice(Math.min(start, index), Math.max(start, index) + 1).filter(r => r.note).map(r => r.note.id);
  }
  return selected.includes(id) ? selected.filter(n => n !== id) : [...selected, id];
}
