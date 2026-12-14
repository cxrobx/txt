// Exercise the built UI in WebKit. All IPC uses in-memory fixtures.
const { webkit } = require('playwright');
const assert = require('node:assert/strict');
const path = require('node:path');
(async () => {
  const browser = await webkit.launch();
  try {
    const page = await browser.newPage({ viewport: { width: 620, height: 680 } });
    page.setDefaultTimeout(15000);
    const errors = [];
    page.on('pageerror', (e) => {
      console.log('PAGE ERROR', e.message);
      errors.push(e);
    });
    await page.route('http://txt.test/**', (r) =>
      r.fulfill({ path: path.join('dist', new URL(r.request().url()).pathname || 'index.html') }),
    );
    await page.addInitScript(() => {
      const events = {};
      const notes = ['Alpha', 'Beta'].map((title, i) => ({
        title,
        title_source: 'manual',
        body: 'original ' + title,
        id: title,
        revision: 'r1',
        kind: i ? 'txt' : 'md',
        modified: Date.now(),
      }));
      window.fire = (event, payload) => events[event]({ event, payload });
      window.calls = [];
      window.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: 'w-0' }, currentWebview: { label: 'w-0' } },
        transformCallback: (fn) => fn,
        invoke: async (cmd, a) => {
          window.calls.push(cmd);
          if (cmd === 'plugin:event|listen') {
            events[a.event] = a.handler;
            return 1;
          }
          if (cmd === 'plugin:window|close') return window.fire('tauri://close-requested');
          if (cmd === 'plugin:menu|new') {
            window.menuItems = a.options.items;
            return [1, 'context'];
          }
          if (cmd === 'plugin:menu|popup') {
            window.popup = window.menuItems;
            return;
          }
          if (cmd === 'trash_note') {
            window.trashArgs = a;
            const i = notes.findIndex(note => note.id === a.id);
            if (window.externalChange && i >= 0) Object.assign(notes[i], { title: 'Beta edited', revision: 'r2' });
            if (i < 0 || notes[i].revision !== a.expectedRevision) throw 'conflict: file changed';
            notes.splice(i, 1);
            await window.fire('notes-changed', { by: 'w-0', id: a.id, trashed_revision: a.expectedRevision });
            return;
          }
          if (cmd === 'pins') return window.pins ?? [];
          if (cmd === 'set_pin') {
            window.pins = a.pinned ? [a.id] : [];
            await window.fire('pins-changed');
            return;
          }
          if (cmd === 'versions') return [
            { number: 2, saved: Date.now(), title: 'Newest version', revision: notes[0].revision },
            { number: 1, saved: Date.now(), title: 'Old version', preview: 'Preview', revision: 'older' },
          ];
          if (cmd === 'snapshot') return { body: 'Restored text', title: 'Old version' };
          if (cmd === 'restore_version') return { ...notes[0], body: 'Restored text', revision: 'r5' };
          if (cmd === 'backlinks') return [notes[1]];
          if (cmd === 'preferences')
            return {
              editor: { font: 'system', delay: 600, size: 15, width: 720, shortcut: 'N' },
              meaning: true,
              titles: true,
              model: 'a',
              title_model: 'b',
            };
          if (cmd === 'save_preferences') {
            window.newSettings = a.prefs;
            return;
          }
          if (cmd === 'checkpoint') {
            if (a.preserve) window.preserved = a.preserve;
            window.draft = a.payload;
            return;
          }
          if (cmd === 'flush_embeddings' && window.pauseClose)
            await new Promise(resolve => { window.finishClose = resolve; });
          if (cmd === 'recovery' && location.search.includes('twice')) {
            return sessionStorage.getItem('conflict') ?? JSON.stringify({
              active: 0,
              tabs: [{ id: 'Beta', kind: 'txt', body: 'my draft', revision: 'r0', savedTitle: 'Base',
                title: 'Base', titleSource: 'manual', status: 'dirty' }],
            });
          }
          if (cmd === 'recovery' && location.search.includes('malformed')) return '{';
          if (cmd === 'recovery' && location.search.includes('transient')) throw 'database busy';
          if (cmd === 'recovery' && location.search.includes('recover'))
            return JSON.stringify({
              active: 0,
              tabs: [{ id: null, body: 'lost work', title: 'New', titleSource: 'manual', kind: 'md', status: 'dirty' }],
            });
          if (cmd === 'list_notes') return structuredClone(notes);
          if (cmd === 'closed_notes') return location.search.includes('closed')
            ? [{ id: 'Beta', closed_at: Date.now() / 1000 }] : [];
          if (cmd === 'embed_status') return { available: false, error: 'offline' };
          if (cmd === 'search_semantic') return [];
          if (cmd === 'search_keyword') {
            window.keyword = a.query;
            await new Promise((r) => setTimeout(r, a.query === 'Alpha' ? 220 : 60));
            return structuredClone(notes.filter((n) => n.title.includes(a.query)));
          }
          if (cmd === 'read_note') return { ...notes.find((n) => n.id === a.id) };
          if (cmd === 'create_note') {
            window.createdBody = a.body;
            if (window.fail) throw 'disk full';
            const n = { ...notes[0], title: a.name, id: 'new', body: a.body, kind: a.kind };
            notes.push(n);
            return n;
          }
          if (cmd === 'save_note') {
            if (window.fail) throw 'disk full';
            const n = notes.find((n) => n.id === a.id);
            if (window.conflict) {
              n.body = 'external';
              n.revision = 'r2';
              throw 'conflict';
            }
            return Object.assign(n, { body: a.body, title: a.title ?? n.title, revision: 'r3' });
          }
        },
      };
    });
    await page.goto('http://txt.test/index.html?note=Alpha');
    const menu = (payload) => page.evaluate((p) => window.fire('menu', p), payload);
    const close = () => page.evaluate(() => window.fire('tauri://close-requested'));
    const body = page.locator('.note:not([hidden]) [aria-label="Note body"]');
    const input = page.locator('.switcher-input');
    await body.waitFor();
    const button = (name) => page.getByRole('button', { name, exact: true });
    const search = page.getByRole('textbox', { name: 'Find', exact: true });
    const replacement = page.getByRole('textbox', { name: 'Replacement', exact: true });
    await menu('replace');
    await search.fill('original');
    await page.locator('.rich-body .match.current').waitFor();
    assert(await search.evaluate((el) => document.activeElement === el));
    await replacement.fill('New');
    await button('Replace all').click();
    assert.equal(await body.innerText(), 'New Alpha');
    await button('Close find').click();
    await menu('save');
    await menu('pin');
    await menu('switch');
    await page.getByText('Pinned', { exact: true }).waitFor();
    assert.equal(await page.locator('.switcher-row').count(), 2);
    await input.fill('type:md');
    await page.getByText('No matching notes.').waitFor();
    assert.equal(await page.locator('.create').count(), 0);
    await input.press('Escape');
    await menu('pin');
    assert.deepEqual(await page.evaluate(() => window.pins), []);
    await menu('history');
    await page.getByText('Old version').click();
    assert.equal(await page.getByText('Newest version').count(), 0);
    await button('Restore this version').waitFor();
    await menu('switch');
    assert.equal(await input.count(), 0);
    await menu('backlinks');
    await page.locator('.library-list button', { hasText: 'Beta' }).waitFor();
    assert.equal(await button('Restore this version').count(), 0);
    await menu('history');
    await page.getByText('Old version').click();
    await button('Restore this version').click();
    await page.getByText('Restored text').waitFor();
    await menu('backlinks');
    await page.locator('.library-list button').click();
    await page.locator('textarea').waitFor();
    await body.fill('a*B a*b');
    await menu('replace');
    await search.fill('a*b');
    await page.locator('.find-mirror .match.current').waitFor();
    await button('Match case').click();
    await page.getByText('1 / 1', { exact: true }).waitFor();
    await button('Match case').click();
    await page.getByText('1 / 2', { exact: true }).waitFor();
    await menu('find-prev');
    await page.getByText('2 / 2', { exact: true }).waitFor();
    await menu('find-next');
    await page.getByText('1 / 2', { exact: true }).waitFor();
    await button('Next match').click();
    await replacement.fill('done');
    await button('Replace').click();
    assert.equal(await body.inputValue(), 'a*B done');
    await button('Replace all').click();
    assert.equal(await body.inputValue(), 'done done');
    await button('Close find').click();
    await menu('save');

    // Live font changes and rescans must not hide the end or move the caret.
    const longText = 'line of sample text '.repeat(300) + ' last-hit last-hit';
    await body.fill(longText);
    await page.evaluate(() => window.fire('preferences-changed', {
      editor: { font: 'mono', size: 24, width: 720, delay: 5000 }, meaning: false,
    }));
    await page.waitForFunction(() => getComputedStyle(document.querySelector('textarea')).fontSize === '24px');
    assert(await body.evaluate(el => el.clientHeight >= el.scrollHeight - 1));
    await menu('find');
    await search.fill('last-hit');
    await page.waitForFunction(() => document.querySelector('.note-scroll').scrollTop > 100);
    await button('Next match').click();
    await page.getByText('2 / 2', { exact: true }).waitFor();
    await body.focus();
    await body.evaluate(el => { el.setSelectionRange(0, 0); document.querySelector('.note-scroll').scrollTop = 0; });
    await page.keyboard.insertText('typed ');
    await page.waitForFunction(() => document.querySelector('.find-mirror')?.textContent.startsWith('typed '));
    assert(await page.evaluate(() => document.querySelector('.note-scroll').scrollTop < 100));
    await menu('prev-tab');
    await page.locator('.note:not([hidden]) .rich-body').waitFor();
    await menu('next-tab');
    await page.getByText('1 / 2', { exact: true }).waitFor();
    await button('Close find').click();
    await body.fill('empty me');
    await menu('replace');
    await search.fill('empty me');
    await replacement.fill('');
    await button('Replace all').click();
    assert.equal(await body.inputValue(), '');
    await button('Close find').click();
    await page.setViewportSize({ width: 360, height: 260 });
    await button('Note actions').click();
    assert(await page.evaluate(() => document.querySelector('.tool-menu').getBoundingClientRect().left >= 0));
    await page.goto('http://txt.test/index.html?settings=1');
    await page.getByLabel('Automatic titles model').fill('');
    await page.getByLabel('Automatic titles', { exact: true }).uncheck();
    await page.getByLabel('Body font').selectOption('mono');
    await button('Save settings').click();
    assert.equal(await page.evaluate(() => window.newSettings.editor.font), 'mono');
    assert.equal(await page.evaluate(() => window.newSettings.titles), false);
    await page.goto('http://txt.test/index.html?capture=1');
    await body.fill('quick quick');
    await button('All tabs').click();
    await page.keyboard.press('Escape');
    await page.locator('.tab-menu').waitFor({ state: 'hidden' });
    assert(!(await page.evaluate(() => window.calls.includes('plugin:window|close'))));
    await menu('replace');
    await search.fill('quick');
    await page.getByText('1 / 2', { exact: true }).waitFor();
    await replacement.fill('draft');
    await replacement.press('Meta+Enter');
    assert.equal(await body.innerText(), 'draft draft');
    assert(!(await page.evaluate(() => window.calls.includes('plugin:window|close'))));
    await button('Close find').click();
    await page.waitForFunction(() => window.draft?.includes('draft draft'));
    await page.keyboard.press('Meta+Enter');
    await page.waitForFunction(() => window.calls.includes('plugin:window|destroy'));
    assert.equal(await page.evaluate(() => window.draft), null);
    assert.equal(await page.evaluate(() => window.createdBody), 'draft draft');
    await page.goto('http://txt.test/index.html?recover=1');
    await page.getByText('Save edits').waitFor();
    assert.equal(await body.innerText(), 'lost work');
    await close();
    assert(!(await page.evaluate(() => window.calls.includes('plugin:window|destroy'))));
    assert(!(await page.evaluate(() => window.calls.includes('create_note'))));
    await button('Save edits').click();
    await page.getByText('Saved', { exact: true }).waitFor();
    await page.goto('http://txt.test/index.html?recover=1');
    await button('Discard draft…').click();
    await button('Cancel').click();
    assert.equal(await body.innerText(), 'lost work');
    await button('Discard draft…').click();
    await button('Discard draft').click();
    await page.getByText('New note', { exact: true }).waitFor();
    await page.waitForFunction(() => window.draft === null);
    assert(!(await page.evaluate(() => window.calls.includes('create_note'))));

    for (const [scenario, expected] of [['transient', 'retry'], ['malformed', 'damaged']]) {
      await page.goto('http://txt.test/index.html?' + scenario);
      await page.waitForFunction(() => window.preserved);
      assert.equal(await page.evaluate(() => window.preserved), expected);
      await body.fill('recoverable again');
      await page.waitForFunction(() => window.draft?.includes('recoverable again'));
    }

    // Trigger an edit after the first close flush. The second check must
    // veto the close and capture that edit even without another keystroke.
    await page.goto('http://txt.test/index.html?note=Beta');
    await body.waitFor();
    await page.evaluate(() => {
      window.pauseClose = true;
      window.closing = window.fire('tauri://close-requested');
    });
    await page.waitForFunction(() => Boolean(window.finishClose));
    await body.fill('edited during close');
    await page.evaluate(() => { window.finishClose(); return window.closing; });
    assert(await page.evaluate(() => window.draft?.includes('edited during close')));
    assert(!(await page.evaluate(() => window.calls.includes('plugin:window|destroy'))));

    // The native menu must act on the clicked row even if the highlight moves.
    const beta = page.locator('.switcher-row:not(.create)', { hasText: 'Beta' });
    const rightClickBeta = async () => {
      await page.evaluate(() => { window.popup = null; });
      await beta.click({ button: 'right' });
      await page.waitForFunction(() => window.popup?.some(item => item.text === 'Move to Trash'));
    };
    const trash = () => page.evaluate(() => window.popup.find(item => item.text === 'Move to Trash').handler.onmessage());
    await page.goto('http://txt.test/index.html?note=Alpha&closed');
    await body.waitFor();
    await menu('switch');
    await page.getByText('Recently closed', { exact: true }).waitFor();
    await rightClickBeta();
    assert(!(await page.evaluate(() => window.trashArgs)));
    await page.locator('.switcher-row', { hasText: 'Alpha' }).hover();
    await trash();
    await beta.waitFor({ state: 'hidden' });
    assert.deepEqual(await page.evaluate(() => window.trashArgs), { id: 'Beta', expectedRevision: 'r1' });
    assert.equal(await body.innerText(), 'original Alpha');
    await input.press('Escape');

    // A changed file must survive. Refresh its revision and keep the search open.
    await page.goto('http://txt.test/index.html?note=Alpha');
    await body.waitFor();
    await menu('switch');
    await input.fill('Beta');
    await rightClickBeta();
    await page.evaluate(() => { window.externalChange = true; });
    await trash();
    await page.locator('.switcher [role=alert]', { hasText: 'changed' }).waitFor();
    await beta.filter({ hasText: 'Beta edited' }).waitFor();
    await rightClickBeta();
    await trash();
    await beta.waitFor({ state: 'hidden' });
    assert.equal(await input.inputValue(), 'Beta');
    assert.equal(await page.evaluate(() => window.trashArgs.expectedRevision), 'r2');
    await input.press('Escape');

    // Trashing the only saved tab leaves the switcher and a blank draft.
    await page.goto('http://txt.test/index.html?note=Beta');
    await body.waitFor();
    await menu('switch');
    await rightClickBeta();
    await trash();
    await beta.waitFor({ state: 'hidden' });
    await input.press('Escape');
    await page.locator('.rich-body').waitFor();
    assert.equal(await body.innerText().then(s => s.trim()), '');
    assert(!(await page.evaluate(() => window.calls.includes('record_closed'))));

    // Another window can only dismiss the exact, clean revision it trashed.
    const trashedElsewhere = revision => page.evaluate(trashed_revision =>
      window.fire('notes-changed', { by: 'w-other', id: 'Beta', trashed_revision }), revision);
    await page.goto('http://txt.test/index.html?note=Beta');
    await body.waitFor();
    await trashedElsewhere('r0');
    assert.equal(await body.inputValue(), 'original Beta');
    await trashedElsewhere('r1');
    await page.locator('.rich-body').waitFor();
    await page.goto('http://txt.test/index.html?note=Beta');
    await body.waitFor();
    await page.evaluate(() => { window.fail = true; });
    await body.fill('draft in a second window');
    await trashedElsewhere('r1');
    assert.equal(await body.inputValue(), 'draft in a second window');

    // Replay the actual checkpoint produced on first launch, with a newer
    // file on disk. A normal Save must never mean Keep mine.
    await page.goto('http://txt.test/index.html?twice');
    await button('Keep mine').waitFor();
    await menu('switch');
    await rightClickBeta();
    await trash();
    await page.locator('.switcher [role=alert]', { hasText: 'resolve' }).waitFor();
    assert(!(await page.evaluate(() => window.trashArgs)));
    await input.press('Escape');
    await page.waitForFunction(() => window.draft?.includes('conflict'));
    await page.evaluate(() => sessionStorage.setItem('conflict', window.draft));
    await page.reload();
    await button('Keep mine').waitFor();
    await menu('save');
    assert(!(await page.evaluate(() => window.calls.includes('save_note'))));
    assert.equal(await body.inputValue(), 'my draft');
    await button('Load theirs').click();
    await page.getByText('Saved', { exact: true }).waitFor();
    assert.equal(await body.inputValue(), 'original Beta');

    // Failed saves must block tab replacement and window close.
    await page.setViewportSize({ width: 620, height: 680 });
    await page.goto('http://txt.test/index.html?note=Alpha');
    await body.waitFor();
    // Tiptap sets the initial caret on its first frame. Wait for focus
    // before selecting text so that initial placement can't undo the selection.
    await page.waitForFunction(() => document.activeElement.matches('.rich-body'));
    await page.keyboard.press('Meta+a');
    await page.keyboard.insertText('new value');
    assert.equal(await body.innerText(), 'new value');
    await page.evaluate(() => (window.fail = true));
    await menu('new-tab');
    await page.getByRole('button', { name: 'All tabs' }).click();
    await page.getByText('Close Other Tabs').click();
    await page.getByText('Retry', { exact: true }).waitFor();
    assert.equal(await page.getByRole('tab').count(), 2);
    await close();
    assert(!(await page.evaluate(() => window.calls.includes('plugin:window|destroy'))));
    await menu('switch');
    await input.fill('Beta');
    await input.press('Enter');
    await input.waitFor({ state: 'hidden' });
    assert.equal(await body.innerText(), 'new value');
    await page.evaluate(() => (window.fail = false));
    await page.getByText('Retry', { exact: true }).click();
    await page.getByText('Saved', { exact: true }).waitFor();
    await menu('switch');
    await input.fill('Alpha');
    await page.waitForFunction(() => window.keyword === 'Alpha');
    await input.fill('Beta');
    await input.press('Enter');
    await page.locator('textarea').waitFor();
    assert.equal(await body.inputValue(), 'original Beta');
    await page.evaluate(() => (window.conflict = true));
    await body.fill('plain *draft*');
    await menu('save');
    await page.getByText('Save a copy').waitFor();
    await page.setViewportSize({ width: 360, height: 260 });
    assert(
      await page.evaluate(
        () => document.querySelector('.banner').scrollWidth <= document.querySelector('.banner').clientWidth,
      ),
    );
    await page.getByText('Save a copy').click();
    await page.getByText('Saved', { exact: true }).waitFor();
    assert.equal(await body.inputValue(), 'plain *draft*');
    await close();
    assert(await page.evaluate(() => window.calls.includes('plugin:window|destroy')));
    assert.deepEqual(errors, []);
    console.log('WebKit editor, recovery, search, context menu and save checks passed');
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
