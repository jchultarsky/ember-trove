import {
  test,
  expect,
  createNode,
  createProject,
  addTask,
  createNote,
  deleteNodesByPrefix,
  shareNode,
  localISO,
  E2E_SUBJECT,
  type APIRequestContext,
} from './fixtures';

/**
 * The prep sheet (readiness, slice 3; #449): one Project on one page,
 * read before a call. A view over reads that exist; each part fails on
 * its own; a sharee sees names and roles only.
 */

const PREFIX = 'e2e prep ';
const MARK = 'e2e prep';

async function wipe(who: APIRequestContext) {
  await deleteNodesByPrefix(who, PREFIX);
  const people: { id: string }[] = await (
    await who.post('/api/people/search', { data: { q: MARK, limit: 500 } })
  ).json();
  for (const p of people) await who.delete(`/api/people/${p.id}`);
  const companies: { id: string; name: string }[] = await (await who.get('/api/companies')).json();
  for (const c of companies.filter((c) => c.name.includes(MARK))) await who.delete(`/api/companies/${c.id}`);
}

test.beforeEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});
test.afterEach(async ({ page, request, otherRequest }) => {
  await page.setExtraHTTPHeaders({});
  await wipe(request);
  await wipe(otherRequest);
});

async function ok(resp: { ok(): boolean; text(): Promise<string> }) {
  expect(resp.ok(), await resp.text()).toBeTruthy();
  return resp;
}

/** A Project with something in every part of the sheet. */
async function seed(request: APIRequestContext) {
  const stamp = Date.now();
  const p = await createProject(request, `${PREFIX}${stamp}`);
  await ok(
    await request.put(`/api/nodes/${p.id}/brief`, {
      data: { headline: 'Renewal in March', pitch: 'They want the pilot extended.', points: [] },
    }),
  );
  const late = await addTask(request, p.id, { title: 'Send the revised quote', due_date: localISO(-2) });
  await addTask(request, p.id, { title: 'Draft the pilot plan' });
  const theirs = await addTask(request, p.id, { title: 'Sign-off from legal' });
  await ok(await request.patch(`/api/tasks/${theirs.id}`, { data: { status: 'waiting' } }));
  const finished = await addTask(request, p.id, { title: 'Kickoff deck' });
  await ok(await request.patch(`/api/tasks/${finished.id}`, { data: { status: 'done' } }));
  for (const data of [
    { title: 'Check-in call', on_day: localISO(-3), node_id: p.id, label: 'call' },
    { title: 'Older call', on_day: localISO(-20), node_id: p.id, label: 'call' },
    { title: 'Go-live', on_day: localISO(10), node_id: p.id, label: 'milestone' },
  ]) {
    await ok(await request.post('/api/events', { data }));
  }
  await createNote(request, p.id, 'They asked about pricing tiers.');
  const ada = await (await ok(await request.post('/api/people', { data: { display_name: `Ada ${MARK} ${stamp}` } }))).json();
  const acme = await (await ok(await request.post('/api/companies', { data: { name: `Acme ${MARK} ${stamp}` } }))).json();
  await ok(await request.put(`/api/people/${ada.id}/companies/${acme.id}`, { data: { title: 'CTO' } }));
  await ok(await request.post(`/api/nodes/${p.id}/people`, { data: { person_id: ada.id, role: 'Sponsor' } }));
  return { p, late, theirs, ada, acme };
}

test('the sheet shows the brief, whose move, what is next, who and what changed', async ({ page, request }) => {
  const { p, late, theirs, ada, acme } = await seed(request);
  await page.goto(`/nodes/${p.id}`);
  await page.getByTestId('open-prep-sheet').click();
  await expect(page).toHaveURL(new RegExp(`/nodes/${p.id}/prep$`));
  const sheet = page.getByTestId('prep-sheet');

  await expect(sheet.getByTestId('prep-brief')).toContainText('Renewal in March');

  const we = sheet.getByTestId('prep-we-owe');
  await expect(we.getByTestId('prep-task')).toHaveText([/Send the revised quote/, /Draft the pilot plan/]);
  await expect(we.getByRole('link', { name: 'Send the revised quote' })).toHaveAttribute(
    'href',
    `/nodes/${p.id}?task=${late.id}`,
  );
  const they = sheet.getByTestId('prep-they-owe');
  await expect(they.getByTestId('prep-task')).toHaveCount(1);
  // Became Waiting today, nobody named yet (#455).
  const theirRow = they.locator(`[data-prep-task="${theirs.id}"]`);
  await expect(theirRow.getByTestId('prep-waiting')).toHaveText('Waiting · since today');
  await expect(theirRow.getByTestId('prep-changed')).toHaveCount(0);
  // Named, and dated back: the sheet says who and for how long.
  await ok(
    await request.put(`/api/tasks/${theirs.id}/waiting`, {
      data: { on: { person: ada.id }, since: localISO(-5), today: localISO(0) },
    }),
  );
  await page.reload();
  await expect(theirRow.getByTestId('prep-waiting')).toHaveText(`Waiting on ${ada.display_name} · 5 days`);
  // Done is nobody's move.
  await expect(sheet).not.toContainText('Kickoff deck');

  await expect(sheet.getByTestId('prep-next').getByTestId('prep-event')).toHaveText([/Go-live/]);

  const who = sheet.getByTestId('prep-people').getByTestId('prep-person');
  await expect(who).toContainText('Sponsor');
  await expect(who.getByRole('link', { name: ada.display_name })).toHaveAttribute('href', `/people/${ada.id}`);
  await expect(who.getByTestId('prep-person-companies')).toContainText('CTO');
  await expect(who.getByRole('link', { name: acme.name })).toHaveAttribute('href', `/companies/${acme.id}`);

  // Since the last call: that call and the note after it, not the older call.
  const changes = sheet.getByTestId('prep-changes');
  await expect(changes.getByTestId('prep-since')).toContainText('Since the last event: Check-in call');
  await expect(changes.getByTestId('prep-change-list')).toContainText('They asked about pricing tiers.');
  await expect(changes.getByTestId('prep-change-list')).toContainText('Check-in call');
  await expect(changes.getByTestId('prep-change-list')).not.toContainText('Older call');
  await changes.getByRole('button', { name: 'Last 30 days' }).click();
  await expect(changes.getByTestId('prep-since')).toContainText('In the last 30 days');
  await expect(changes.getByTestId('prep-change-list')).toContainText('Older call');
});

test('one part that fails to load leaves the rest on screen', async ({ page, request }) => {
  const { p } = await seed(request);
  await page.route(`**/api/nodes/${p.id}/tasks`, (route) => route.fulfill({ status: 500, body: '{}' }));
  await page.goto(`/nodes/${p.id}/prep`);
  const sheet = page.getByTestId('prep-sheet');
  await expect(sheet.getByTestId('prep-moves')).toContainText('Couldn\u2019t load the tasks');
  await expect(sheet.getByTestId('prep-brief')).toContainText('Renewal in March');
  await expect(sheet.getByTestId('prep-people').getByTestId('prep-person')).toHaveCount(1);
  await expect(sheet.getByTestId('prep-change-list')).toContainText('They asked about pricing tiers.');
});

test("a sharee sees names and roles, and none of the owner's companies", async ({ page, request }) => {
  const { p, ada, acme } = await seed(request);
  await shareNode(request, p.id, 'e2e-other-user');
  await page.setExtraHTTPHeaders({ 'x-e2e-subject': 'other' });
  await page.goto(`/nodes/${p.id}/prep`);
  const who = page.getByTestId('prep-people').getByTestId('prep-person');
  await expect(who).toContainText(ada.display_name);
  await expect(who).toContainText('Sponsor');
  await expect(who.getByRole('link')).toHaveCount(0);
  await expect(page.getByTestId('prep-sheet')).not.toContainText(acme.name);
  await expect(page.getByTestId('prep-we-owe').getByTestId('prep-task')).toHaveCount(2);
  expect(E2E_SUBJECT).toBe('e2e-test-user');
});

test('a node that is not a Project has no prep sheet', async ({ page, request }) => {
  const a = await createNode(request, `${PREFIX}article ${Date.now()}`);
  await page.goto(`/nodes/${a.id}`);
  await expect(page.locator('main')).toBeVisible();
  await expect(page.getByTestId('open-prep-sheet')).toHaveCount(0);
  await page.goto(`/nodes/${a.id}/prep`);
  await expect(page.getByTestId('prep-not-a-project')).toBeVisible();
});

test('the sheet fits a phone and prints without the app around it', async ({ page, request }) => {
  const { p } = await seed(request);
  await page.setViewportSize({ width: 375, height: 800 });
  // On a phone it is in the header's menu: a long title needs the width.
  await page.goto(`/nodes/${p.id}`);
  await expect(page.getByTestId('open-prep-sheet')).toBeHidden();
  await page.getByRole('button', { name: 'Actions' }).click();
  await page.getByTestId('open-prep-sheet-menu').click();
  await expect(page).toHaveURL(new RegExp(`/nodes/${p.id}/prep$`));
  await expect(page.getByTestId('prep-change-list')).toBeVisible();
  const sideways = await page.evaluate(() => {
    const main = document.getElementById('main-content')!;
    return main.scrollWidth - main.clientWidth;
  });
  expect(sideways).toBeLessThanOrEqual(0);
  await page.emulateMedia({ media: 'print' });
  await expect(page.locator('aside.app-chrome')).toBeHidden();
  await expect(page.getByRole('button', { name: 'Print' })).toBeHidden();
  await expect(page.getByTestId('prep-brief')).toBeVisible();
});
