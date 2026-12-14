import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createSaver } from '../src/saving.mjs';

function deferred() {
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}

const doc = { id: 'a', title: 'Plan', title_source: 'manual', kind: 'md', body: 'old', revision: '1' };
function setup(api, initial = {}) {
  let tab = { ...doc, key: 1, titleSource: 'manual', savedTitle: doc.title, savedBody: doc.body,
    status: 'saved', loadKey: 0, ...initial };
  const update = (_, patch) => { tab = { ...tab, ...patch }; };
  const saver = createSaver({ api, get: () => tab, update });
  const edit = patch => { update(1, patch); saver.queue(1, patch); };
  return { ...saver, edit, tab: () => tab };
}

test('concurrent flushes drain edits made during first save, preserving the newer title', async () => {
  const first = deferred(), calls = [];
  const s = setup({
    create: (...args) => { calls.push(args); return first.promise; },
    save: async (...args) => { calls.push(args); return { ...doc, title: 'Latest', revision: '2' }; },
  }, { id: null, name: 'Plan' });
  s.edit({ body: 'first' });
  const close = s.flush(1);
  s.edit({ title: 'Latest', body: 'second' });
  const blur = s.flush(1);
  assert.equal(s.clean(1), false);
  first.resolve(doc);
  await Promise.all([blur, close]);
  assert.deepEqual(calls, [['Plan', 'first', 'md'], ['a', 'second', 'Latest', '1']]);
  assert.equal(s.tab().title, 'Latest');
  assert.equal(s.tab().savedBody, 'second');
  assert.equal(s.clean(1), true);
});

test('a failed title save plus later text both survive until a successful retry', async () => {
  const first = deferred(), calls = [];
  const s = setup({ save: (...args) => { calls.push(args); return calls.length === 1 ? first.promise : { ...doc, title: 'Edited' }; } });
  s.edit({ title: 'Edited' });
  const close = s.flush(1);
  s.edit({ body: 'latest' });
  first.reject('disk full');
  await close;
  assert.equal(s.tab().status, 'error');
  assert.equal(s.clean(1), false);
  await s.flush(1);
  assert.deepEqual(calls[1], ['a', 'latest', 'Edited', '1']);
  assert.equal(s.clean(1), true);
});

test('conflicts survive blur and close, and a copy continues as a separate plain file', async () => {
  let saves = 0, copy;
  const s = setup({
    save: async () => { saves++; throw 'conflict'; },
    read: async () => ({ ...doc, body: 'theirs', revision: '2' }),
    create: async (...args) => { copy = args; return { ...doc, id: 'b', kind: 'txt', title: 'Plan copy' }; },
  }, { kind: 'txt' });
  s.edit({ body: 'mine' });
  await s.flush(1);
  s.edit({ body: '*more*' });
  await s.flush(1);
  assert.equal(saves, 1);
  assert.equal(s.clean(1), false);
  assert.equal(s.tab().status, 'conflict');
  await s.flush(1, 'copy');
  assert.deepEqual(copy, ['Plan copy', '*more*', 'txt']);
  assert.equal(s.tab().id, 'b');
  assert.equal(s.clean(1), true);
});

test('Keep mine still checks the competing revision and stops on a third edit', async () => {
  let disk = '2';
  const revisions = [];
  const s = setup({
    save: async (_, body, title, revision) => {
      revisions.push(revision);
      if (revision !== disk) throw 'conflict';
      return { ...doc, body, revision: '4' };
    },
    read: async () => ({ ...doc, body: 'theirs', revision: disk }),
  });
  s.edit({ body: 'mine' });
  await s.flush(1);
  disk = '3';
  await s.flush(1, 'overwrite');
  assert.equal(s.tab().status, 'conflict');
  await s.flush(1, 'overwrite');
  assert.deepEqual(revisions, ['1', '2', '3']);
  assert.equal(s.clean(1), true);
});

test('reloading never drops an edit made while the read was pending', async () => {
  const disk = deferred();
  const s = setup({ read: () => disk.promise }, { status: 'conflict' });
  s.edit({ body: 'mine' });
  const reload = s.reload(1);
  s.edit({ body: 'newer' });
  disk.resolve({ ...doc, body: 'theirs' });
  await reload;
  assert.equal(s.tab().body, 'newer');
  assert.equal(s.clean(1), false);
  await s.reload(1);
  assert.equal(s.tab().body, 'theirs');
  assert.equal(s.clean(1), true);
});

test('a competing manual title conflicts but an auto title yields to a typed title', async () => {
  for (const source of ['manual', 'auto']) {
    const s = setup({
      save: async (_, body, title, revision) => {
        if (revision === '1') throw 'conflict';
        return { ...doc, title };
      },
      read: async () => ({ ...doc, title: 'Other', title_source: source, revision: '2' }),
    });
    s.edit({ title: 'Mine' });
    await s.flush(1);
    assert.equal(s.tab().status, source === 'manual' ? 'conflict' : 'saved');
    assert.equal(s.tab().title, 'Mine');
  }
});

test('erasing a draft before the debounce expires leaves nothing behind', async () => {
  const s = setup({}, { id: null });
  s.edit({ body: '' });
  await s.flush(1);
  assert.equal(s.clean(1), true);
});
