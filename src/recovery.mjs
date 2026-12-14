// Clean tabs need only an id. Keep the unsaved text of dirty tabs independent
// of the autosave timer, even if a file is moved or changes during a crash.
export function snapshotWindow(tabs, active) {
  const entries = tabs.map(t => {
    if (t.id && t.status === 'saved') return { id: t.id };
    if (!t.id && !t.body && !t.title) return {};
    return { id: t.id, kind: t.kind, revision: t.revision, body: t.body, title: t.title,
      titleSource: t.titleSource, savedTitle: t.savedTitle, name: t.name, status: t.status };
  });
  if (!entries.some(t => t.id || t.body || t.title)) return null;
  return JSON.stringify({ active: tabs.findIndex(t => t.key === active), tabs: entries });
}

export async function restoreWindow(payload, read, fromDoc, draft) {
  const session = JSON.parse(payload);
  const tabs = [];
  let active;
  for (const [i, saved] of session.tabs.entries()) {
    const disk = saved.id && await read(saved.id).catch(() => null);
    if (!disk && saved.id && saved.body == null) continue;
    let tab = disk ? fromDoc(disk) : draft(saved.name);
    if (saved.body != null) {
      const typed = saved.titleSource === 'manual' ? saved.title : saved.titleSource === 'derived' ? '' : null;
      // A replacement file needs its own title even if only the body was dirty.
      const titleChange = typed != null && (!disk || saved.title !== saved.savedTitle);
      const titleSaved = typed === '' ? disk?.title_source === 'derived' : disk?.title === typed?.trim();
      const matches = disk && disk.body === saved.body && (!titleChange || titleSaved);
      if (!matches && saved.status !== 'saved') {
        // Only explicit approval can replace a disk revision that differs
        // from the one seen when the draft was written.
        const conflict = disk && disk.revision !== saved.revision;
        tab = { ...tab, kind: saved.kind, body: saved.body, title: saved.title, titleSource: saved.titleSource,
          status: conflict ? 'conflict' : 'recovered', conflictRevision: conflict ? disk.revision : null,
          work: { body: saved.body, ...(titleChange ? { title: typed } : {}) } };
      }
    }
    tabs.push(tab);
    if (i === session.active) active = tab.key;
  }
  return { tabs, active: active ?? tabs[0]?.key };
}

// At most one IPC write in flight. Coalesce under disk pressure, and queue
// the final deletion behind any previous write so clean exits stay clean.
export function checkpointer(write, onError) {
  let running, next;
  async function drain() {
    while (next !== undefined) {
      const payload = next;
      next = undefined;
      try { await write(payload); } catch (error) { onError(error); }
    }
    running = null;
  }
  return payload => {
    next = payload;
    if (!running) running = Promise.resolve().then(drain);
    return running;
  };
}
