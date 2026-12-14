import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Schema } from '@tiptap/pm/model';
import { matches, replaceRanges, richMatches } from '../src/find.mjs';
import { snapshotWindow, restoreWindow, checkpointer } from '../src/recovery.mjs';

test('find treats regex punctuation and replacement dollar signs literally', () => {
  const original = '😀 A[.+] and a[.+]';
  const hits = matches(original, 'a[.+]', false);
  assert.equal(hits[0].from, 3);
  assert.equal(matches(original, 'a[.+]', true).length, 1);
  assert.equal(replaceRanges(original, hits, '$&'), '😀 $& and $&');
  assert.equal(replaceRanges(original, hits, ''), '😀  and ');
  assert.deepEqual(matches(original, ''), []);
});

test('rich find spans marks, but never joins distinct paragraphs', () => {
  const schema = new Schema({ nodes: { doc: { content: 'paragraph+' }, paragraph: { content: 'text*' }, text: {} }, marks: { strong: {} } });
  const doc = schema.node('doc', null, [
    schema.node('paragraph', null, [schema.text('abc'), schema.text('def', [schema.mark('strong')])]),
    schema.node('paragraph', null, [schema.text('abc')])
  ]);
  assert.deepEqual(richMatches(doc, 'cde', true), [{ from: 3, to: 6 }]);
  assert.deepEqual(richMatches(doc, 'fabc', true), []);
  assert.deepEqual(richMatches(doc, 'abc', true), [{ from: 1, to: 4 }, { from: 9, to: 12 }]);
});

const clean = { key: 1, id:'one', body:'saved body', status:'saved' };
const dirty = { key: 2, id:'two', revision:'v1', title:'Typed', savedTitle:'Old', titleSource:'manual', kind:'txt', body:'my edit', status:'dirty' };
const fromDoc = doc => ({ ...doc, key: doc.id, status:'saved' });
const draft = name => ({ key:'draft', name, status:'saved' });

test('recovery stores clean ids only, preserves active tab, and flags external conflicts', async () => {
  const data = snapshotWindow([clean,dirty],2);
  assert.ok(!data.includes(clean.body));
  const result = await restoreWindow(data, async id => ({ id, body:'disk', revision:'v2' }), fromDoc, draft);
  assert.equal(result.active,'two');
  assert.equal(result.tabs[0].body,'disk');
  assert.equal(result.tabs[1].status,'conflict');
  assert.equal(result.tabs[1].conflictRevision,'v2');
  assert.deepEqual(result.tabs[1].work, { title:'Typed', body:'my edit' });
});

test('deleted originals and brand new drafts recover as unsaved notes', async () => {
  const data = snapshotWindow([dirty,{ ...dirty, key:3, id:null }],2);
  const result = await restoreWindow(data, async () => { throw Error('removed'); }, fromDoc, draft);
  for (const t of result.tabs) {
    assert.equal(t.status,'recovered');
    assert.ok(!t.id);
    assert.equal(t.body,'my edit');
    assert.equal(t.kind,'txt');
  }
  assert.equal(snapshotWindow([{ key:1, body:'', title:'' }],1),null);
});

test('a save completed before a crash is not replayed', async () => {
  const result = await restoreWindow(snapshotWindow([dirty], 2), async () => ({ ...dirty, revision:'v3' }), fromDoc, draft);
  assert.equal(result.tabs[0].status,'saved');
});

test('checkpoints coalesce, clean close always wins over a slow write', async () => {
  const calls = [];
  let finish;
  const wait = new Promise(resolve => { finish = resolve; });
  const save = checkpointer(async data => { calls.push(data); await wait; }, assert.fail);
  save('first');
  await Promise.resolve();
  save('next'); save('latest');
  const close = save(null);
  finish();
  await close;
  assert.deepEqual(calls,['first',null]);
});

test('a missing file keeps its manual title when only its body was edited', async () => {
  const data = snapshotWindow([{ ...dirty, savedTitle: dirty.title }], 2);
  const result = await restoreWindow(data, async () => null, fromDoc, draft);
  assert.deepEqual(result.tabs[0].work, { title: dirty.title, body: dirty.body });
});

test('a completed title clear is recognized by its derived title after a crash', async () => {
  const data = snapshotWindow([{ ...dirty, title: '', titleSource: 'derived' }], 2);
  const read = async () => ({ id: dirty.id, body: dirty.body, title: dirty.body, title_source: 'derived', revision: 'v2' });
  const result = await restoreWindow(data, read, fromDoc, draft);
  assert.equal(result.tabs[0].status, 'saved');
});
