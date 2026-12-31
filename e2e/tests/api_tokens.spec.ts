import {
  test,
  expect,
  addTask,
  createNode,
  createProject,
  tasksOf,
  deleteNodesByPrefix,
  localISO,
  type APIRequestContext,
  type Page,
} from './fixtures';

/**
 * Personal API tokens (#412): made on the page, shown once, used as a
 * bearer, refused outside its scope, revoked and deleted.
 *
 * A bearer value with the token prefix is checked before the e2e bypass,
 * so a call made with it runs as the token, not as the bypass identity.
 */

const SECRET = /^et_pat_[0-9a-f]{64}$/;

async function wipeTokens(request: APIRequestContext) {
  await request.post('/api/tokens/revoke-all');
  const list = await (await request.get('/api/tokens')).json();
  for (const t of list) await request.delete(`/api/tokens/${t.id}`);
}

const NOTE_NODES = 'e2e tok notes ';
const PEOPLE = 'e2e tok person ';

async function wipePeople(request: APIRequestContext) {
  const list = await (await request.get('/api/people?limit=500')).json();
  for (const p of list) {
    if (p.display_name.startsWith(PEOPLE)) await request.delete(`/api/people/${p.id}`);
  }
}

test.beforeEach(async ({ request }) => {
  await wipeTokens(request);
  await deleteNodesByPrefix(request, NOTE_NODES);
  await wipePeople(request);
});
test.afterEach(async ({ request }) => {
  await wipeTokens(request);
  await deleteNodesByPrefix(request, NOTE_NODES);
  await wipePeople(request);
});

async function makeToken(
  page: Page,
  name: string,
  // peopleRead makes a token with people:read alone.
  opts: {
    notesWrite?: boolean;
    nodesWrite?: boolean;
    peopleRead?: boolean;
    tasksWrite?: boolean;
    // Exact scope names to tick, for the create scopes.
    also?: string[];
  } = {},
): Promise<string> {
  await page.goto('/tokens');
  await page.getByTestId('new-token').click({ timeout: 15_000 });
  await expect(page.getByTestId('token-create')).toBeVisible();
  await page.getByRole('textbox', { name: 'Name' }).fill(name);
  if (opts.notesWrite) await page.getByRole('checkbox', { name: /^notes:write/ }).check();
  if (opts.nodesWrite) {
    await page.getByRole('checkbox', { name: /^nodes:write/ }).check();
    // Ticking nodes:write ticks projects:close too (#481), which can be
    // unticked: a helper's token holds it only when asked for.
    const close = page.getByRole('checkbox', { name: /^projects:close/ });
    await expect(close).toBeChecked();
    if (!(opts.also ?? []).includes('projects:close')) await close.uncheck();
  }
  if (opts.tasksWrite) await page.getByRole('checkbox', { name: /^tasks:write/ }).check();
  for (const scope of opts.also ?? []) {
    await page.getByRole('checkbox', { name: new RegExp(`^${scope}`) }).check();
  }
  // Anchored: nodes:read's words mention people:read.
  if (opts.peopleRead) {
    await page.getByRole('checkbox', { name: /^people:read/ }).check();
    await page.getByRole('checkbox', { name: /^nodes:read/ }).uncheck();
  }
  await page.getByRole('button', { name: 'Create token' }).click();
  const reveal = page.getByTestId('token-reveal');
  await expect(reveal).toBeVisible();
  const secret = (await reveal.getByTestId('token-secret').textContent()) ?? '';
  expect(secret).toMatch(SECRET);
  return secret;
}

function asToken(secret: string) {
  return { headers: { Authorization: `Bearer ${secret}` } };
}

// Tokens are renewed more often than made: the list leads, and the create
// form opens from the header.
test('the New token form opens from its button and closes again', async ({ page }) => {
  await page.goto('/tokens');
  const opener = page.getByTestId('new-token');
  const form = page.getByTestId('token-create');
  await expect(opener).toBeVisible({ timeout: 15_000 });
  await expect(form).toHaveCount(0);
  await expect(opener).toHaveAttribute('aria-expanded', 'false');

  const name = page.getByRole('textbox', { name: 'Name' });
  await opener.click();
  await expect(opener).toHaveAttribute('aria-expanded', 'true');
  await expect(name).toBeFocused();

  // Escape closes the form, not the page, and gives the keyboard back.
  await name.press('Escape');
  await expect(form).toHaveCount(0);
  await expect(page.getByTestId('tokens-page')).toBeVisible();
  await expect(opener).toBeFocused();

  await opener.click();
  await form.getByRole('button', { name: 'Cancel' }).click();
  await expect(form).toHaveCount(0);

  // The button does nothing while a secret is on the page.
  await makeToken(page, 'e2e tok opener');
  await expect(form).toHaveCount(0);
  await expect(opener).toHaveAttribute('aria-disabled', 'true');
  await opener.click({ force: true });
  await expect(form).toHaveCount(0);
  await expect(page.getByTestId('token-reveal')).toBeVisible();
});

test('a token is shown once, reads nodes and nothing else', async ({ page, request }) => {
  const secret = await makeToken(page, 'e2e tok reader');
  const reveal = page.getByTestId('token-reveal');
  // Done waits for the "stored it" box.
  const done = reveal.getByRole('button', { name: 'Done' });
  await expect(done).toHaveAttribute('aria-disabled', 'true');
  // aria-disabled, not disabled (it keeps the keyboard): a click does nothing.
  await done.click({ force: true });
  await expect(reveal).toBeVisible();
  await reveal.getByRole('checkbox', { name: /stored this token/ }).check();
  await done.click();
  await expect(reveal).toHaveCount(0);
  await expect(page.locator('body')).not.toContainText(secret.slice(7));

  const row = page.getByTestId('token-row').filter({ hasText: 'e2e tok reader' });
  await expect(row.getByTestId('token-status')).toHaveText('Active');
  await expect(row.getByTestId('token-prefix')).toHaveText(`${secret.slice(0, 13)}…`);
  await expect(row.getByTestId('token-last-used')).toHaveText('Never used');

  expect((await request.get('/api/nodes', asToken(secret))).status()).toBe(200);
  expect((await request.post('/api/search', { ...asToken(secret), data: { q: 'e2e' } })).status()).not.toBe(403);
  for (const [method, path] of [
    ['GET', '/api/people'],
    ['GET', '/api/export'],
    ['GET', '/api/tokens'],
    ['POST', '/api/nodes'],
  ] as const) {
    const resp = await request.fetch(path, { method, ...asToken(secret), data: {} });
    expect(resp.status(), `${method} ${path}`).toBe(403);
  }

  await page.reload();
  await expect(row.getByTestId('token-last-used')).toContainText('Last used');
});

test('a revoked token stops at once, and only then can its record go', async ({ page, request }) => {
  const secret = await makeToken(page, 'e2e tok revoke');
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();
  const row = page.getByTestId('token-row').filter({ hasText: 'e2e tok revoke' });
  await expect(row.getByRole('button', { name: 'Delete record' })).toHaveCount(0);

  await row.getByRole('button', { name: 'Revoke' }).click();
  await page.getByRole('group', { name: 'Confirm revoke' }).getByRole('button', { name: 'Revoke' }).click();
  await expect(row.getByTestId('token-status')).toHaveText('Revoked');

  const resp = await request.get('/api/nodes', asToken(secret));
  expect(resp.status()).toBe(401);
  expect(await resp.text()).toContain('token_revoked');

  await row.getByRole('button', { name: 'Delete record' }).click();
  await page
    .getByRole('group', { name: 'Confirm delete record' })
    .getByRole('button', { name: 'Delete record' })
    .click();
  await expect(row).toHaveCount(0);
});

test('revoke all stops every token', async ({ page, request }) => {
  const one = await makeToken(page, 'e2e tok one');
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();
  const two = await makeToken(page, 'e2e tok two');
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();

  const danger = page.getByTestId('token-danger');
  await danger.getByRole('button', { name: 'Revoke all tokens' }).click();
  await danger.getByRole('group', { name: 'Confirm revoke all' }).getByRole('button', { name: 'Revoke all' }).click();
  await expect(page.getByTestId('token-status').filter({ hasText: 'Active' })).toHaveCount(0);
  for (const s of [one, two]) {
    expect((await request.get('/api/nodes', asToken(s))).status()).toBe(401);
  }
});

test('the sidebar links to the page', async ({ page }) => {
  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await page.getByRole('link', { name: 'API tokens' }).click();
  await expect(page).toHaveURL(/\/tokens$/);
  await expect(page.getByRole('heading', { name: 'API tokens' })).toBeVisible();
});

test('a notes:write token adds a note that History marks, and changes none', async ({ page, request }) => {
  const project = await createProject(request, `${NOTE_NODES}${Date.now()}`);
  const secret = await makeToken(page, 'e2e tok writer', { notesWrite: true });
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();
  const row = page.getByTestId('token-row').filter({ hasText: 'e2e tok writer' });
  await expect(row).toContainText('notes:write');

  const made = await request.post(`/api/nodes/${project.id}/notes`, {
    ...asToken(secret),
    data: { body: 'e2e tok note from the agent' },
  });
  expect(made.status()).toBe(201);
  const note = await made.json();
  expect(note.via_token).toBe(true);

  // It may add notes only: never change or delete one.
  for (const [method, path] of [
    ['PATCH', `/api/notes/${note.id}`],
    ['DELETE', `/api/notes/${note.id}`],
    ['PUT', `/api/nodes/${project.id}`],
  ] as const) {
    const resp = await request.fetch(path, { method, ...asToken(secret), data: { body: 'changed' } });
    expect(resp.status(), `${method} ${path}`).toBe(403);
  }

  await page.goto(`/nodes/${project.id}`);
  const card = page.getByTestId('history-note').filter({ hasText: 'e2e tok note from the agent' });
  await expect(card.getByTestId('note-via-token')).toHaveText('via API token \u201ce2e tok writer\u201d');
  // A note typed in the app has no mark.
  const typed = await request.post(`/api/nodes/${project.id}/notes`, { data: { body: 'e2e tok typed' } });
  expect(typed.ok()).toBeTruthy();
  await page.reload();
  const plain = page.getByTestId('history-note').filter({ hasText: 'e2e tok typed' });
  await expect(plain).toBeVisible();
  await expect(plain.getByTestId('note-via-token')).toHaveCount(0);
});

test('notes:edit corrects a note at its version, typed or not', async ({
  page,
  request,
}) => {
  const project = await createProject(request, `${NOTE_NODES}edit ${Date.now()}`);
  const writer = asToken(await makeToken(page, 'e2e tok note writer', { notesWrite: true }));
  const editor = asToken(await makeToken(page, 'e2e tok note editor', { also: ['notes:edit'] }));

  const made = await request.post(`/api/nodes/${project.id}/notes`, {
    ...writer,
    data: { body: 'e2e tok note, wrong day' },
  });
  expect(made.status()).toBe(201);
  const note = await made.json();
  const typed = await (
    await request.post(`/api/nodes/${project.id}/notes`, { data: { body: 'e2e tok typed by hand' } })
  ).json();
  const patch = (id: string, data: object) =>
    request.fetch(`/api/notes/${id}`, { method: 'PATCH', ...editor, data });

  // No version, or a colour: refused from the request alone.
  expect((await patch(note.id, { body: 'x' })).status()).toBe(422);
  expect(
    (await patch(note.id, { body: 'x', color: 'rose', expected_updated_at: note.updated_at })).status(),
  ).toBe(422);
  // A stale version is a 412.
  expect(
    (await patch(note.id, { body: 'x', expected_updated_at: '2020-01-01T00:00:00Z' })).status(),
  ).toBe(412);
  // A note typed in the app is corrected too, and names the token then.
  expect(
    (
      await patch(typed.id, {
        body: 'e2e tok typed by hand, corrected',
        expected_updated_at: typed.updated_at,
      })
    ).status(),
  ).toBe(200);

  const fixed = await patch(note.id, {
    body: 'e2e tok note, right day',
    expected_updated_at: note.updated_at,
  });
  expect(fixed.status()).toBe(200);
  const saved = await fixed.json();
  expect(saved.created_at).toBe(note.created_at);
  expect(saved.edited_at).toBeTruthy();
  // The version it used is spent.
  expect(
    (await patch(note.id, { body: 'again', expected_updated_at: note.updated_at })).status(),
  ).toBe(412);
  // It adds and deletes nothing.
  expect(
    (await request.post(`/api/nodes/${project.id}/notes`, { ...editor, data: { body: 'x' } })).status(),
  ).toBe(403);
  expect((await request.delete(`/api/notes/${note.id}`, editor)).status()).toBe(403);

  await page.goto(`/nodes/${project.id}`);
  const card = page.getByTestId('history-note').filter({ hasText: 'e2e tok note, right day' });
  await expect(card.getByTestId('note-edited')).toBeVisible();
  await expect(card.getByTestId('note-via-token')).toHaveText(
    'via API token \u201ce2e tok note editor\u201d',
  );
  await expect(
    page
      .getByTestId('history-note')
      .filter({ hasText: 'e2e tok typed by hand, corrected' })
      .getByTestId('note-via-token'),
  ).toBeVisible();
});

test('notes:delete deletes a note at its version, typed or not, and restores none', async ({
  page,
  request,
}) => {
  const project = await createProject(request, `${NOTE_NODES}delete ${Date.now()}`);
  const writer = asToken(await makeToken(page, 'e2e tok note writer', { notesWrite: true }));
  const remover = asToken(
    await makeToken(page, 'e2e tok note remover', { also: ['notes:delete'] }),
  );

  const made = await request.post(`/api/nodes/${project.id}/notes`, {
    ...writer,
    data: { body: 'e2e tok note to delete' },
  });
  expect(made.status()).toBe(201);
  const note = await made.json();
  const typed = await (
    await request.post(`/api/nodes/${project.id}/notes`, { data: { body: 'e2e tok typed by hand' } })
  ).json();
  const del = (id: string, version?: string) =>
    request.delete(`/api/notes/${id}`, {
      ...remover,
      ...(version ? { params: { expected_updated_at: version } } : {}),
    });

  // No version is a 422, a stale one a 412.
  expect((await del(note.id)).status()).toBe(422);
  expect((await del(note.id, '2020-01-01T00:00:00Z')).status()).toBe(412);

  expect((await del(note.id, note.updated_at)).status()).toBe(204);
  expect((await del(note.id, note.updated_at)).status()).toBe(404);
  // A note typed in the app goes the same way.
  expect((await del(typed.id, typed.updated_at)).status()).toBe(204);
  // It restores nothing; the session still can.
  expect((await request.post(`/api/notes/${note.id}/restore`, remover)).status()).toBe(403);

  expect((await request.post(`/api/notes/${typed.id}/restore`)).ok()).toBeTruthy();

  await page.goto(`/nodes/${project.id}`);
  const notes = page.getByTestId('history-note');
  await expect(notes.filter({ hasText: 'e2e tok typed by hand' })).toBeVisible();
  await expect(notes.filter({ hasText: 'e2e tok note to delete' })).toHaveCount(0);
  // History says each was deleted with a token, and never what it said.
  const deleted = page.locator('[data-testid="history-change"][data-action="note_deleted"]');
  await expect(deleted).toHaveCount(2);
  await expect(deleted.first()).toContainText('via an API token');
  await expect(deleted.filter({ hasText: 'e2e tok' })).toHaveCount(0);
  // The trash is closed to every token.
  expect((await request.get('/api/notes/trash', remover)).status()).toBe(403);
});

test('a nodes:write token saves a body or a Brief at the version it read, marked, and nothing else', async ({
  page,
  request,
}) => {
  const project = await createProject(request, `${NOTE_NODES}${Date.now()}`);
  const secret = await makeToken(page, 'e2e tok editor', { nodesWrite: true });
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();

  const read = await (await request.get(`/api/nodes/${project.id}`, asToken(secret))).json();
  const version = read.updated_at;
  const saved = await request.put(`/api/nodes/${project.id}`, {
    ...asToken(secret),
    data: { body: 'e2e tok body from the agent', expected_updated_at: version },
  });
  expect(saved.status()).toBe(200);
  // The version it read is gone now: a second save from it is refused.
  const stale = await request.put(`/api/nodes/${project.id}`, {
    ...asToken(secret),
    data: { body: 'e2e tok stale', expected_updated_at: version },
  });
  expect(stale.status()).toBe(412);
  const fresh = (await saved.json()).updated_at;
  for (const data of [
    { body: 'x' },
    { status: 'archived', body: 'x', expected_updated_at: fresh },
  ]) {
    const resp = await request.put(`/api/nodes/${project.id}`, { ...asToken(secret), data });
    expect(resp.status(), JSON.stringify(data)).toBe(422);
  }
  // A title is another scope's (#517): refused, and the refusal names it.
  const titled = await request.put(`/api/nodes/${project.id}`, {
    ...asToken(secret),
    data: { title: 'renamed', body: 'x', expected_updated_at: fresh },
  });
  expect(titled.status()).toBe(403);
  expect(await titled.text()).toContain('nodes:rename');
  for (const [method, path] of [
    ['DELETE', `/api/nodes/${project.id}`],
    ['DELETE', `/api/nodes/${project.id}/brief`],
    ['POST', `/api/nodes/${project.id}/notes`],
  ] as const) {
    const resp = await request.fetch(path, { method, ...asToken(secret), data: {} });
    expect(resp.status(), `${method} ${path}`).toBe(403);
  }

  // A Brief: the one written in the app goes to History when the token's replaces it.
  const typed = await request.put(`/api/nodes/${project.id}/brief`, {
    data: { headline: 'e2e tok typed brief', pitch: '', points: [] },
  });
  expect(typed.ok()).toBeTruthy();
  const brief = await request.put(`/api/nodes/${project.id}/brief`, {
    ...asToken(secret),
    data: {
      headline: 'e2e tok agent brief',
      pitch: '',
      points: [],
      expected_updated_at: (await typed.json()).updated_at,
    },
  });
  expect(brief.status()).toBe(200);
  expect((await brief.json()).via_token).toBe(true);

  await page.goto(`/nodes/${project.id}`);
  await expect(page.getByTestId('node-body')).toHaveText('e2e tok body from the agent');
  await expect(page.getByTestId('brief-via-token')).toHaveText('via API token \u201ce2e tok editor\u201d');
  await expect(
    page.getByTestId('history-change').filter({ hasText: 'via an API token' }),
  ).not.toHaveCount(0);
  const versions = page.getByTestId('node-versions');
  await versions.getByRole('button', { name: /Versions/ }).click();
  await expect(versions.getByTestId('version-via-token')).toHaveCount(1);
  await expect(versions.getByTestId('version-via-token')).toContainText('e2e tok editor');
});

test('renew hands a new secret once, keeps the scopes, and stops the old one', async ({ page, request }) => {
  const old = await makeToken(page, 'e2e tok renew', { notesWrite: true });
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();

  // A token reads its own record (and no other), whatever its scopes.
  const me = await request.get('/api/tokens/current', asToken(old));
  expect(me.status()).toBe(200);
  const self = await me.json();
  expect(self.name).toBe('e2e tok renew');
  expect(self.scopes).toEqual(['nodes:read', 'notes:write']);
  expect(self).not.toHaveProperty('note');
  expect((await request.get('/api/tokens', asToken(old))).status()).toBe(403);
  expect(
    (await request.post(`/api/tokens/${self.id}/renew`, { ...asToken(old), data: { days: 7 } })).status(),
  ).toBe(403);

  const row = page.getByTestId('token-row').filter({ hasText: 'e2e tok renew' });
  await row.getByRole('button', { name: 'Renew' }).click();
  await page.getByRole('group', { name: 'Confirm renew' }).getByRole('button', { name: 'Renew' }).click();
  const reveal = page.getByTestId('token-reveal');
  await expect(reveal).toBeVisible();
  const fresh = (await reveal.getByTestId('token-secret').textContent()) ?? '';
  expect(fresh).toMatch(SECRET);
  expect(fresh).not.toBe(old);
  await reveal.getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();

  const oldCall = await request.get('/api/nodes', asToken(old));
  expect(oldCall.status()).toBe(401);
  expect(await oldCall.text()).toContain('token_revoked');
  const now = await (await request.get('/api/tokens/current', asToken(fresh))).json();
  expect(now.scopes).toEqual(['nodes:read', 'notes:write']);
  expect(now.id).not.toBe(self.id);

  // The old row is revoked and offers no Renew; the new one is active.
  const rows = page.getByTestId('token-row').filter({ hasText: 'e2e tok renew' });
  await expect(rows).toHaveCount(2);
  const revoked = rows.filter({ has: page.getByTestId('token-status').filter({ hasText: 'Revoked' }) });
  // The old record is in its own group, apart from the token that works.
  const inGroup = (group: string) =>
    page.getByTestId(group).getByTestId('token-row').filter({ hasText: 'e2e tok renew' });
  await expect(inGroup('active-tokens').getByTestId('token-status')).toHaveText('Active');
  await expect(inGroup('old-tokens').getByTestId('token-status')).toHaveText('Revoked');
  await expect(revoked.getByRole('button', { name: 'Renew' })).toHaveCount(0);
  await expect(revoked.getByTestId('token-expiry')).toHaveCount(0);
  await expect(
    rows.filter({ has: page.getByTestId('token-status').filter({ hasText: 'Active' }) }),
  ).toHaveCount(1);
});

test('a people:read token finds a person by name or address and is told nothing else', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const made = await request.post('/api/people', {
    data: {
      display_name: `${PEOPLE}Ada ${stamp}`,
      company: 'Analytical Engines',
      emails: [{ label: 'work', value: `ada${stamp}@engines.example`, preferred: true }],
      phones: [{ label: 'cell', value: '+1 555 0199', preferred: false }],
      notes: 'met at the salon',
    },
  });
  expect(made.ok()).toBeTruthy();
  const ada = await made.json();

  const reader = await makeToken(page, 'e2e tok nodes only');
  const people = await makeToken(page, 'e2e tok people', { peopleRead: true });

  // A token without the scope has no directory.
  expect((await request.get('/api/people/directory', asToken(reader))).status()).toBe(403);

  const search = await request.post('/api/people/directory/search', {
    ...asToken(people),
    data: { q: `ada${stamp}@engines` },
  });
  expect(search.status()).toBe(200);
  const found = await search.json();
  expect(found.more).toBe(false);
  expect(found.people).toEqual([
    {
      id: ada.id,
      display_name: `${PEOPLE}Ada ${stamp}`,
      company: 'Analytical Engines',
      position: null,
      emails: [`ada${stamp}@engines.example`],
    },
  ]);
  // Never by phone.
  const byPhone = await request.post('/api/people/directory/search', {
    ...asToken(people),
    data: { q: '555 0199' },
  });
  expect((await byPhone.json()).people).toEqual([]);

  const one = await request.get(`/api/people/directory/${ada.id}`, asToken(people));
  expect(one.status()).toBe(200);
  expect(JSON.stringify(await one.json())).not.toContain('salon');

  // The card itself and the rest of People stay closed.
  for (const [m, url] of [
    ['GET', '/api/people'],
    ['GET', `/api/people/${ada.id}`],
    ['POST', '/api/people/search'],
    ['GET', '/api/nodes'],
  ] as const) {
    const res = await request.fetch(url, { method: m, ...asToken(people), data: m === 'POST' ? {} : undefined });
    expect(res.status(), `${m} ${url}`).toBe(403);
  }
});

test('a tasks:write token adds and changes a task and deletes none', async ({ page, request }) => {
  const project = await createProject(request, `${NOTE_NODES}${Date.now()}`);
  const secret = await makeToken(page, 'e2e tok tasks', { tasksWrite: true });

  const made = await request.post(`/api/nodes/${project.id}/tasks`, {
    ...asToken(secret),
    data: { title: 'e2e tok task' },
  });
  expect(made.status()).toBe(201);
  const task = await made.json();

  const done = await request.patch(`/api/tasks/${task.id}`, {
    ...asToken(secret),
    data: { status: 'done' },
  });
  expect(done.status()).toBe(200);
  expect((await done.json()).status).toBe('done');

  for (const [m, url] of [
    ['DELETE', `/api/tasks/${task.id}`],
    ['PUT', '/api/tasks/reorder'],
    ['POST', `/api/tasks/${task.id}/dependencies`],
  ] as const) {
    const res = await request.fetch(url, { method: m, ...asToken(secret), data: {} });
    expect(res.status(), `${m} ${url}`).toBe(403);
  }
  // The task is still there, done, as the owner sees it.
  const listed = await (await request.get(`/api/nodes/${project.id}/tasks`)).json();
  expect(listed.map((t: { id: string; status: string }) => [t.id, t.status])).toEqual([
    [task.id, 'done'],
  ]);
});

test('the create scopes make a node, a link, a person on it and an event, and change nothing', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const secret = await makeToken(page, 'e2e tok create', {
    also: ['nodes:create', 'edges:write', 'people:write', 'events:read', 'events:write'],
  });
  const as = asToken(secret);

  // nodes:create: a Project, marked in its Activity.
  const made = await request.post('/api/nodes', {
    ...as,
    data: { title: `${NOTE_NODES}made ${stamp}`, node_type: 'project' },
  });
  expect(made.status()).toBe(201);
  const project = await made.json();
  const audit = await (
    await request.get(`/api/nodes/${project.id}/activity?scope=audit`)
  ).json();
  const created = audit.find((e: { action: string }) => e.action === 'created');
  expect(created?.metadata?.via_token).toBe(true);

  // edges:write: a related_to link to another of the owner's nodes.
  const other = await createProject(request, `${NOTE_NODES}other ${stamp}`);
  const edge = await request.post('/api/edges', {
    ...as,
    data: { source_id: project.id, target_id: other.id, edge_type: 'related_to' },
  });
  expect(edge.status()).toBe(201);
  const edgeId = (await edge.json()).id;

  // people:write: a new person, put on the Project.
  const person = await request.post('/api/people', {
    ...as,
    data: { display_name: `${PEOPLE}Bea ${stamp}` },
  });
  expect(person.status()).toBe(201);
  const personId = (await person.json()).id;
  const member = await request.post(`/api/nodes/${project.id}/people`, {
    ...as,
    data: { person_id: personId, role: 'sponsor' },
  });
  expect(member.status()).toBe(201);

  // events:write and events:read: an event on the Project, read back.
  const day = new Date(Date.now() + 3 * 86_400_000).toISOString().slice(0, 10);
  const event = await request.post('/api/events', {
    ...as,
    data: { title: `${NOTE_NODES}call ${stamp}`, on_day: day, label: 'call', node_id: project.id },
  });
  expect(event.status()).toBe(201);
  const eventId = (await event.json()).id;
  expect(
    (await request.put(`/api/events/${eventId}/people/${personId}`, as)).status(),
  ).toBe(200);
  const listed = await (await request.get(`/api/nodes/${project.id}/events`, as)).json();
  expect(listed.events.map((e: { id: string }) => e.id)).toEqual([eventId]);

  // Nothing can be changed or deleted.
  for (const [m, url] of [
    ['DELETE', `/api/nodes/${project.id}`],
    ['DELETE', `/api/edges/${edgeId}`],
    ['DELETE', `/api/people/${personId}`],
    ['PUT', `/api/people/${personId}`],
    ['DELETE', `/api/events/${eventId}`],
    ['PUT', `/api/events/${eventId}`],
    ['GET', '/api/people'],
  ] as const) {
    const res = await request.fetch(url, { method: m, ...as, data: m === 'PUT' ? {} : undefined });
    expect(res.status(), `${m} ${url}`).toBe(403);
  }
});

test('edges:delete frees a node from its home so edges:write can give it another', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const first = await createNode(request, `${NOTE_NODES}area one ${stamp}`, { node_type: 'area' });
  const second = await createNode(request, `${NOTE_NODES}area two ${stamp}`, { node_type: 'area' });
  const project = await createProject(request, `${NOTE_NODES}moved ${stamp}`);
  const home = (parent: string) => ({
    data: { source_id: parent, target_id: project.id, edge_type: 'contains' },
  });
  const made = await request.post('/api/edges', home(first.id));
  expect(made.status()).toBe(201);
  const edgeId = (await made.json()).id;

  // edges:write alone: a second home is refused, and the first can't go.
  const writer = asToken(await makeToken(page, 'e2e tok link', { also: ['edges:write'] }));
  expect((await request.post('/api/edges', { ...writer, ...home(second.id) })).status()).toBe(422);
  const no = await request.delete(`/api/edges/${edgeId}`, writer);
  expect(no.status()).toBe(403);
  expect(await no.text()).toContain('edges:delete');

  // edges:delete removes it, and makes nothing.
  const remover = asToken(await makeToken(page, 'e2e tok unlink', { also: ['edges:delete'] }));
  expect((await request.post('/api/edges', { ...remover, ...home(second.id) })).status()).toBe(403);
  expect((await request.delete(`/api/edges/${edgeId}`, remover)).status()).toBe(204);
  expect((await request.delete(`/api/edges/${edgeId}`, remover)).status()).toBe(404);

  // The node is free: the new home goes on.
  expect((await request.post('/api/edges', { ...writer, ...home(second.id) })).status()).toBe(201);
  const now = await (await request.get(`/api/nodes/${project.id}/home`)).json();
  expect(now.home.node.id).toBe(second.id);
});

test('tasks:delete deletes a task; tasks:write alone does not', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${NOTE_NODES}cleanup ${stamp}`);
  const made = await request.post(`/api/nodes/${project.id}/tasks`, {
    data: { title: `old plan ${stamp}` },
  });
  expect(made.status()).toBe(201);
  const taskId = (await made.json()).id;
  const listed = async () =>
    ((await (await request.get(`/api/nodes/${project.id}/tasks`)).json()) as { id: string }[]).map(
      (t) => t.id,
    );

  // tasks:write alone changes a task and can't delete it.
  const writer = asToken(await makeToken(page, 'e2e tok tasks only', { tasksWrite: true }));
  const no = await request.delete(`/api/tasks/${taskId}`, writer);
  expect(no.status()).toBe(403);
  expect(await no.text()).toContain('tasks:delete');
  expect(await listed()).toEqual([taskId]);

  // tasks:delete deletes it, changes nothing and brings nothing back.
  const remover = asToken(await makeToken(page, 'e2e tok task delete', { also: ['tasks:delete'] }));
  const patch = await request.patch(`/api/tasks/${taskId}`, { ...remover, data: { title: 'x' } });
  expect(patch.status()).toBe(403);
  expect((await request.delete(`/api/tasks/${taskId}`, remover)).status()).toBe(204);
  expect(await listed()).toEqual([]);
  expect((await request.delete(`/api/tasks/${taskId}`, remover)).status()).toBe(404);
  expect((await request.post(`/api/tasks/${taskId}/restore`, remover)).status()).toBe(403);
});

test('nodes:write parks a project; closing it needs projects:close and cascades with no confirmation', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${NOTE_NODES}close ${stamp}`);
  const task = await addTask(request, project.id, { title: `e2e tok open ${stamp}` });
  const put = (secret: string, state: string) =>
    request.put(`/api/nodes/${project.id}/project-state`, {
      ...asToken(secret),
      data: { state },
    });

  // nodes:write: park and make active, never close.
  const write = await makeToken(page, 'e2e tok state', { nodesWrite: true });
  expect((await put(write, 'parked')).status()).toBe(200);
  expect((await (await request.get(`/api/nodes/${project.id}`)).json()).project_state).toBe(
    'parked',
  );
  expect((await put(write, 'active')).status()).toBe(200);
  const refused = await put(write, 'complete');
  expect(refused.status()).toBe(403);
  expect(await refused.text()).toContain('projects:close');
  // A node save that names the state is refused, not ignored.
  const read = await (await request.get(`/api/nodes/${project.id}`, asToken(write))).json();
  const save = await request.put(`/api/nodes/${project.id}`, {
    ...asToken(write),
    data: { body: 'x', expected_updated_at: read.updated_at, project_state: 'parked' },
  });
  expect(save.status()).toBe(422);
  expect(await save.text()).toContain('/project-state');

  // Renewed with projects:close ticked (#481), the same token closes; the
  // old secret, which never could, stops at once.
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();
  const row = page
    .getByTestId('token-row')
    .filter({ hasText: 'e2e tok state' })
    .filter({ has: page.getByTestId('token-status').filter({ hasText: 'Active' }) });
  // The row says what the token can't do (#485).
  await expect(row.getByTestId('token-cannot')).toContainText('close Projects');
  await expect(row.getByTestId('token-cannot')).not.toContainText('park Projects');
  await row.getByRole('button', { name: 'Renew' }).click();
  const choices = row.getByTestId('renew-scopes');
  await expect(choices.getByRole('checkbox', { name: /^nodes:write/ })).toBeChecked();
  await expect(choices.getByRole('checkbox', { name: /^projects:close/ })).not.toBeChecked();
  await choices.getByRole('checkbox', { name: /^projects:close/ }).check();
  await page.getByRole('group', { name: 'Confirm renew' }).getByRole('button', { name: 'Renew' }).click();
  const reveal = page.getByTestId('token-reveal');
  await expect(reveal).toBeVisible();
  const close = (await reveal.getByTestId('token-secret').textContent()) ?? '';
  expect(close).toMatch(SECRET);
  expect((await put(write, 'complete')).status()).toBe(401);
  const renewed = await (await request.get('/api/tokens/current', asToken(close))).json();
  expect(renewed.name).toBe('e2e tok state');
  expect(renewed.scopes).toContain('projects:close');

  await reveal.getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();
  await expect(row.getByTestId('token-cannot')).toContainText('add notes');
  await expect(row.getByTestId('token-cannot')).not.toContainText('close Projects');

  // projects:close: the close goes through with its open task, no plan asked for.
  const closed = await put(close, 'complete');
  expect(closed.status()).toBe(200);
  expect((await closed.json()).project_state).toBe('complete');
  expect((await tasksOf(request, project.id)).map((t) => [t.id, t.status])).toEqual([
    [task.id, 'cancelled'],
  ]);
  // History says a token made it.
  const history = await (
    await request.get(`/api/nodes/${project.id}/activity?scope=history`)
  ).json();
  const change = history.find(
    (e: { action: string; metadata: { to?: string } }) =>
      e.action === 'project_state_changed' && e.metadata?.to === 'complete',
  );
  expect(change?.metadata?.via_token).toBe(true);
});

test('favorites:write manages node favorites and never sees a web link', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const LINK = `e2e tok fav link ${stamp}`;
  const wipeLinks = async () => {
    for (const f of await (await request.get('/api/favorites')).json()) {
      if (f.label.startsWith('e2e tok fav link ')) await request.delete(`/api/favorites/${f.id}`);
    }
  };
  await wipeLinks();
  try {
    const one = await createNode(request, `${NOTE_NODES}fav one ${stamp}`);
    const two = await createNode(request, `${NOTE_NODES}fav two ${stamp}`);
    const link = await request.post('/api/favorites', {
      data: { url: `https://example.com/?session=${stamp}`, label: LINK },
    });
    expect(link.ok()).toBeTruthy();
    const linkId = (await link.json()).id;

    const secret = await makeToken(page, 'e2e tok fav', { also: ['favorites:write'] });
    const as = asToken(secret);
    const add = (nodeId: string) =>
      request.post('/api/favorites', { ...as, data: { node_id: nodeId, label: 'x' } });
    expect((await add(one.id)).status()).toBe(201);
    expect((await add(two.id)).status()).toBe(201);

    // The token's list holds node favorites only.
    const listed = await (await request.get('/api/favorites', as)).json();
    expect(listed.every((f: { url: string | null }) => f.url === null)).toBe(true);
    expect(JSON.stringify(listed)).not.toContain(LINK);

    // A web link can't be added, and removing one reads as a missing one.
    const planted = await request.post('/api/favorites', {
      ...as,
      data: { url: 'https://example.com/sign-in', label: 'Sign in' },
    });
    expect(planted.status()).toBe(422);
    expect((await request.delete(`/api/favorites/${linkId}`, as)).status()).toBe(404);

    // Reverse the node favorites: the link keeps its place.
    const full = async () => (await (await request.get('/api/favorites')).json()) as { id: string; url: string | null }[];
    const linkAt = (await full()).findIndex((f) => f.id === linkId);
    const reversed = listed.map((f: { id: string }) => f.id).reverse();
    const reorder = await request.patch('/api/favorites/reorder', {
      ...as,
      data: { ids: reversed },
    });
    expect(reorder.status()).toBe(200);
    const after = await full();
    expect(after.findIndex((f) => f.id === linkId)).toBe(linkAt);
    expect(after.filter((f) => f.url === null).map((f) => f.id)).toEqual(reversed);

    // A node favorite goes; the node-wide pin stays closed.
    const mine = (await (await request.get('/api/favorites', as)).json()).find(
      (f: { node_id: string }) => f.node_id === one.id,
    );
    expect((await request.delete(`/api/favorites/${mine.id}`, as)).status()).toBe(204);
    const pin = await request.put(`/api/nodes/${two.id}/pin`, { ...as, data: { pinned: true } });
    expect(pin.status()).toBe(403);
  } finally {
    await wipeLinks();
  }
});

// #487: what the Review lists as not debriefed, a token can settle.
test("events:write writes a call's debrief, marked, and says when none is needed", async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${NOTE_NODES}debrief ${stamp}`);
  const yesterday = localISO(-1);
  const eventOf = async (title: string) =>
    (
      await (
        await request.post('/api/events', {
          data: { title: `${NOTE_NODES}${title} ${stamp}`, on_day: yesterday, node_id: project.id },
        })
      ).json()
    ).id as string;
  const call = await eventOf('call');
  const trip = await eventOf('trip');
  const secret = await makeToken(page, 'e2e tok debrief', { also: ['events:write', 'events:read'] });
  const as = asToken(secret);
  const debrief = (data: object) =>
    request.post(`/api/nodes/${project.id}/debrief`, {
      ...as,
      data: { event_id: call, note: `agreed ${stamp}`, today: localISO(0), ...data },
    });

  const tasks = await debrief({ we_owe: [{ title: 'send it' }] });
  expect(tasks.status()).toBe(403);
  expect(await tasks.text()).toContain('tasks:write');
  expect((await debrief({ brief: { pitch: 'new' } })).status()).toBe(422);
  expect((await debrief({})).status()).toBe(201);
  expect((await request.put(`/api/events/${trip}/no-debrief-needed`, as)).status()).toBe(204);

  const read = async (id: string) => (await request.get(`/api/events/${id}`, as)).json();
  expect((await read(call)).debriefed).toBe(true);
  expect((await read(trip)).no_debrief_needed).toBe(true);
  expect((await tasksOf(request, project.id)).length).toBe(0);

  await page.goto(`/nodes/${project.id}`);
  const note = page.getByTestId('history-note').filter({ hasText: `agreed ${stamp}` });
  await expect(note.getByTestId('note-via-token')).toBeVisible();
});

// #488: two scopes, and no delete without a third (#517). A token's limit
// is the app's since #517; the route tests hold it (the proxy here cuts a
// request of that size before the API sees it).
test('files:write attaches a file, files:read gets it back, and only files:delete deletes', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${NOTE_NODES}files ${stamp}`);
  const writer = asToken(await makeToken(page, 'e2e tok upload', { also: ['files:write'] }));
  const reader = asToken(await makeToken(page, 'e2e tok download', { also: ['files:read'] }));
  const url = `/api/nodes/${project.id}/attachments`;
  const file = (buffer: Buffer) => ({
    multipart: { file: { name: `summary-${stamp}.txt`, mimeType: 'text/plain', buffer } },
  });

  const made = await request.post(url, { ...writer, ...file(Buffer.from(`hello ${stamp}`)) });
  expect(made.status()).toBe(201);
  const id = (await made.json()).id as string;
  // What the old 10 MB limit refused is stored now.
  const big = await request.post(url, { ...writer, ...file(Buffer.alloc(10 * 1024 * 1024 + 1, 'x')) });
  expect(big.status()).toBe(201);
  const bigId = (await big.json()).id as string;

  const refused = await request.get(url, writer);
  expect(refused.status()).toBe(403);
  expect(await refused.text()).toContain('files:read');
  expect((await request.post(url, { ...reader, ...file(Buffer.from('x')) })).status()).toBe(403);
  const ids = async () =>
    ((await (await request.get(url, reader)).json()) as { id: string }[]).map((a) => a.id).sort();
  expect(await ids()).toEqual([id, bigId].sort());
  const got = await request.get(`/api/attachments/${id}/download`, reader);
  expect(await got.text()).toBe(`hello ${stamp}`);
  for (const as of [writer, reader]) {
    const no = await request.delete(`/api/attachments/${id}`, as);
    expect(no.status()).toBe(403);
    expect(await no.text()).toContain('files:delete');
  }
  // files:delete deletes, and reads nothing.
  const deleter = asToken(await makeToken(page, 'e2e tok unfile', { also: ['files:delete'] }));
  expect((await request.get(url, deleter)).status()).toBe(403);
  expect((await request.delete(`/api/attachments/${bigId}`, deleter)).status()).toBe(204);
  expect((await request.delete(`/api/attachments/${bigId}`, deleter)).status()).toBe(404);
  expect(await ids()).toEqual([id]);

  const audit = await (
    await request.get(`/api/nodes/${project.id}/activity?scope=audit`)
  ).json();
  const upload = audit.find((e: { action: string }) => e.action === 'attachment_uploaded');
  expect(upload?.metadata?.via_token).toBe(true);
  const gone = audit.find((e: { action: string }) => e.action === 'attachment_deleted');
  expect(gone?.metadata?.via_token).toBe(true);
  expect(gone?.metadata?.filename).toBe(`summary-${stamp}.txt`);
});

// Deleting saved versions is a scope of its own (2026-12-25).
test('versions:delete removes old versions and nothing else does', async ({ page, request }) => {
  const project = await createProject(request, `${NOTE_NODES}versions ${Date.now()}`);
  const url = `/api/nodes/${project.id}`;
  for (const body of ['one', 'two', 'three', 'four']) {
    expect((await request.put(url, { data: { body } })).ok()).toBeTruthy();
  }
  const reader = asToken(await makeToken(page, 'e2e tok read', { nodesWrite: true }));
  const cleaner = asToken(await makeToken(page, 'e2e tok clean', { also: ['versions:delete'] }));
  const list = async () =>
    (await (await request.get(`${url}/versions`, reader)).json()) as {
      id: string;
      body: string;
      is_current?: boolean;
    }[];
  const [four, , two, one] = await list();
  expect(four.is_current).toBe(true);

  const refused = await request.delete(`${url}/versions/${one.id}`, reader);
  expect(refused.status()).toBe(403);
  expect(await refused.text()).toContain('versions:delete');
  expect((await request.delete(`${url}/versions/${four.id}`, cleaner)).status()).toBe(422);
  expect((await request.delete(`${url}/versions`, cleaner)).status()).toBe(422);

  expect((await request.delete(`${url}/versions/${two.id}`, cleaner)).status()).toBe(204);
  expect((await request.delete(`${url}/versions/${two.id}`, cleaner)).status()).toBe(404);
  const all = await request.delete(`${url}/versions?through=${four.id}`, cleaner);
  expect(await all.json()).toEqual({ deleted: 2 });
  expect((await list()).map((v) => v.body)).toEqual(['four']);
});

// #517: a title needs nodes:rename beside nodes:write, at a version, and
// Activity keeps the old one.
test('nodes:rename renames at a version and Activity keeps the old title', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const old = `${NOTE_NODES}rename ${stamp}`;
  const project = await createProject(request, old);
  const url = `/api/nodes/${project.id}`;
  const writer = asToken(await makeToken(page, 'e2e tok body', { nodesWrite: true }));
  const renamer = asToken(
    await makeToken(page, 'e2e tok rename', { nodesWrite: true, also: ['nodes:rename'] }),
  );
  const at = async () => (await (await request.get(url)).json()).updated_at as string;

  const refused = await request.put(url, {
    ...writer,
    data: { title: `${old} b`, expected_updated_at: await at() },
  });
  expect(refused.status()).toBe(403);
  expect(await refused.text()).toContain('nodes:rename');
  const unversioned = await request.put(url, { ...renamer, data: { title: `${old} b` } });
  expect(unversioned.status()).toBe(422);
  const stale = await request.put(url, {
    ...renamer,
    data: { title: `${old} b`, expected_updated_at: '2020-01-01T00:00:00Z' },
  });
  expect(stale.status()).toBe(412);

  const renamed = await request.put(url, {
    ...renamer,
    data: { title: `${old} b`, expected_updated_at: await at() },
  });
  expect(renamed.status()).toBe(200);
  expect((await renamed.json()).title).toBe(`${old} b`);

  const audit = await (await request.get(`${url}/activity?scope=audit`)).json();
  const line = audit.find((e: { action: string }) => e.action === 'renamed');
  expect(line?.metadata?.from).toBe(old);
  expect(line?.metadata?.to).toBe(`${old} b`);
  expect(line?.metadata?.via_token).toBe(true);
  // A rename alone is no edit of the body: no version, no "edited" line.
  expect(audit.filter((e: { action: string }) => e.action === 'edited')).toEqual([]);
});

// Draft or published needs nodes:publish beside nodes:write, at a version,
// is in History, and changes nobody's access.
test('nodes:publish sets draft or published and nothing about sharing', async ({
  page,
  request,
}) => {
  const project = await createProject(request, `${NOTE_NODES}publish ${Date.now()}`);
  const url = `/api/nodes/${project.id}`;
  const writer = asToken(await makeToken(page, 'e2e tok body', { nodesWrite: true }));
  const publisher = asToken(
    await makeToken(page, 'e2e tok publish', { nodesWrite: true, also: ['nodes:publish'] }),
  );
  const at = async () => (await (await request.get(url)).json()).updated_at as string;
  const grants = async () => (await request.get(`${url}/permissions`)).json();
  const before = await grants();
  const put = async (as: ReturnType<typeof asToken>, data: object) =>
    request.put(url, { ...as, data });

  const refused = await put(writer, { status: 'published', expected_updated_at: await at() });
  expect(refused.status()).toBe(403);
  expect(await refused.text()).toContain('nodes:publish');
  expect((await put(publisher, { status: 'published' })).status()).toBe(422);
  const stale = { status: 'published', expected_updated_at: '2020-01-01T00:00:00Z' };
  expect((await put(publisher, stale)).status()).toBe(412);
  const archived = await put(publisher, { status: 'archived', expected_updated_at: await at() });
  expect(archived.status()).toBe(422);

  const published = await put(publisher, { status: 'published', expected_updated_at: await at() });
  expect(published.status()).toBe(200);
  expect((await published.json()).status).toBe('published');
  expect(await grants()).toEqual(before);
  const history = await (await request.get(`${url}/activity?scope=history`)).json();
  const line = history.find((e: { action: string }) => e.action === 'lifecycle_changed');
  expect(line?.metadata).toMatchObject({ from: 'draft', to: 'published', via_token: true });
  // A status alone is no edit of the body.
  const audit = await (await request.get(`${url}/activity?scope=audit`)).json();
  expect(audit.filter((e: { action: string }) => e.action === 'edited')).toEqual([]);
});

test('people:details reads a full card and people:edit changes only what it names', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const phone = { label: 'cell', value: '+1 555 0199', preferred: true };
  const made = await request.post('/api/people', {
    data: {
      display_name: `${PEOPLE}Card ${stamp}`,
      company: 'Analytical Engines',
      phones: [phone],
      notes: 'met at the salon',
      birthday: { month: 12, day: 10, year: null },
    },
  });
  expect(made.ok()).toBeTruthy();
  const url = `/api/people/${(await made.json()).id}`;
  const token = asToken(
    await makeToken(page, 'e2e tok card', { also: ['people:details', 'people:edit'] }),
  );
  const reader = asToken(await makeToken(page, 'e2e tok no card'));
  expect((await request.get(url, reader)).status()).toBe(403);

  const card = await (await request.get(url, token)).json();
  expect(card.phones).toEqual([phone]);
  expect(card.notes).toBe('met at the salon');

  const change = { expected_updated_at: card.updated_at, position: 'Countess' };
  const saved = await request.patch(url, { ...token, data: change });
  expect(saved.status()).toBe(200);
  expect(Object.keys(await saved.json()).sort()).toEqual(['id', 'updated_at']);
  const after = await (await request.get(url, token)).json();
  expect(after).toEqual({ ...card, position: 'Countess', updated_at: after.updated_at });

  // The version it read is gone now, and the replace and delete are closed.
  expect((await request.patch(url, { ...token, data: change })).status()).toBe(412);
  expect((await request.put(url, { ...token, data: card })).status()).toBe(403);
  expect((await request.delete(url, token)).status()).toBe(403);
});
