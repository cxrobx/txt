// One writer per tab. Pending edits are snapshots (including any outstanding
// title change). A failed write never consumes the only copy of an edit.
export function createSaver({ api, get, update, delay = 600 }) {
  const pending = new Map(), running = new Map(), timers = new Map();
  const cancel = key => { clearTimeout(timers.get(key)); timers.delete(key); };
  const clean = key => get(key)?.status === 'saved' && !pending.has(key) && !running.has(key);

  function queue(key, patch) {
    const tab = get(key);
    if (!tab) return;
    pending.set(key, { body: tab.body, ...pending.get(key), ...patch });
    if (tab.status === 'conflict' || tab.status === 'recovered') return;
    update(key, { status: 'dirty' });
    cancel(key);
    timers.set(key, setTimeout(() => flush(key), typeof delay === 'function' ? delay() : delay));
  }

  async function save(tab, work, action) {
    if (action === 'copy') {
      const name = (tab.titleSource === 'derived' ? 'Untitled' : tab.title) + ' copy';
      return api.create(name, work.body, tab.kind);
    }
    if (!tab.id) {
      if (!work.body.trim() && !work.title?.trim()) return null;
      return api.create(work.title ?? tab.name, work.body, tab.kind);
    }
    const write = revision => api.save(tab.id, work.body, work.title ?? null, revision);
    if (action === 'overwrite') return write(tab.conflictRevision);
    try {
      return await write(tab.revision);
    } catch (error) {
      if (!String(error).startsWith('conflict')) throw error;
      const disk = await api.read(tab.id);
      // A title-only change can coexist with body edits. Two different
      // manual titles still require a choice, even with identical bodies.
      if (disk.body === tab.savedBody && (work.title == null || disk.title_source !== 'manual'
          || disk.title === tab.savedTitle || disk.title === work.title.trim())) {
        try { return await write(disk.revision); }
        catch (retry) { if (!String(retry).startsWith('conflict')) throw retry; }
      }
      update(tab.key, { conflictRevision: disk.revision });
      throw error;
    }
  }

  async function drain(key, action) {
    while (pending.has(key)) {
      cancel(key);
      const tab = get(key);
      if (!tab || (['conflict', 'recovered'].includes(tab.status) && !action)) return;
      const work = pending.get(key);
      pending.delete(key);
      try {
        const meta = await save(tab, work, action);
        const next = pending.get(key);
        const patch = { status: next ? 'dirty' : 'saved', error: null, conflictRevision: null };
        if (meta) {
          Object.assign(patch, { id: meta.id, kind: meta.kind, name: null, revision: meta.revision,
            created: meta.created ?? tab.created, modified: meta.modified, savedBody: work.body, savedTitle: meta.title, savedTitleSource: meta.title_source });
          if (next?.title == null) Object.assign(patch, { title: meta.title, titleSource: meta.title_source });
        }
        update(key, patch);
        action = null;
      } catch (error) {
        pending.set(key, { ...work, ...pending.get(key) });
        cancel(key);
        const conflict = String(error).startsWith('conflict');
        if (conflict && action === 'overwrite') {
          const disk = await api.read(tab.id).catch(() => null);
          update(key, { conflictRevision: disk?.revision });
        }
        update(key, { status: conflict ? 'conflict' : 'error', error: String(error) });
        return;
      }
    }
  }

  async function flush(key, action = null) {
    if (running.has(key)) return running.get(key);
    cancel(key);
    if (action === 'copy' && !pending.has(key)) pending.set(key, { body: get(key).body });
    const promise = drain(key, action).finally(() => running.delete(key));
    running.set(key, promise);
    return promise;
  }

  async function reload(key) {
    if (running.has(key)) return;
    const tab = get(key), before = pending.get(key);
    const doc = await api.read(tab.id);
    if (get(key) !== tab || pending.get(key) !== before || running.has(key)) return;
    cancel(key);
    pending.delete(key);
    update(key, { body: doc.body, savedBody: doc.body, savedTitle: doc.title, savedTitleSource: doc.title_source, title: doc.title,
      titleSource: doc.title_source, revision: doc.revision, modified: doc.modified,
      loadKey: tab.loadKey + 1, status: 'saved', error: null, conflictRevision: null });
  }

  function discardDraft(key) {
    const tab = get(key);
    if (!tab || tab.id || tab.status !== 'recovered' || running.has(key)) return false;
    cancel(key);
    pending.delete(key);
    return true;
  }

  return { queue, flush, clean, reload, discardDraft, hasEdits: key => pending.has(key) || running.has(key) };
}
