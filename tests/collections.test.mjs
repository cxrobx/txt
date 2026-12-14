import { test } from 'node:test';
import assert from 'node:assert/strict';
import { collectionFilter, selectRows } from '../src/collections.mjs';

test('calendar filters use local midnight and exclude future modifications', () => {
  const day = (date, hour) => new Date(2026, 2, date, hour).getTime();
  const now = new Date(day(9, 15));
  const check = name => [day(7, 23), day(8, 1), day(8, 23), day(9, 0), day(9, 16)]
    .map(modified => ({ modified })).map(collectionFilter(name, [], now));
  assert.deepEqual(check('Today'), [false, false, false, true, false]);
  assert.deepEqual(check('Yesterday'), [false, true, true, false, false]);
  assert.equal(check('This Week')[3], true);
  assert.equal(check('This Week')[4], false);
  assert(collectionFilter('Pinned', ['a'])({ id: 'a' }));
  assert(collectionFilter('Untitled', [])({ title: 'Untitled 2' }));
  assert(!collectionFilter('Untitled', [])({ title: 'Untitled film project' }));
});

test('selection is reversible, follows visible order and skips the create row', () => {
  const rows = [{ note: { id: 'a' } }, { create: 'new' }, { note: { id: 'b' } }, { note: { id: 'c' } }];
  const range = selectRows(rows, ['c'], 'c', 0, true);
  assert.deepEqual(range, ['a', 'b', 'c']);
  assert.deepEqual(selectRows(rows, range, 'a', 2, false), ['a', 'c']);
  assert.deepEqual(selectRows(rows, [], 'gone', 3, true), ['c']);
});
