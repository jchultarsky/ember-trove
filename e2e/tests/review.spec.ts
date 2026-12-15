import { test, expect, createProject, addTask, deleteNodesByPrefix, localISO } from './fixtures';
import type { APIRequestContext } from '@playwright/test';

/**
 * The weekly review (#460, slice 1): what they owe, what we owe, the week
 * ahead and the quiet projects, on one page.
 */

// Projects, people and events of this spec all hold this mark.
const MARK = 'e2e rv ';

async function wipe(request: APIRequestContext) {
  await deleteNodesByPrefix(request, MARK);
  const people: { id: string; display_name: string }[] = await (await request.get('/api/people')).json();
  for (const p of people.filter((p) => p.display_name.startsWith(MARK))) {
    await request.delete(`/api/people/${p.id}`);
  }
}

test.beforeEach(async ({ request }) => {
  await wipe(request);
});
test.afterEach(async ({ request }) => {
  await wipe(request);
  // The review day back to its default (#460, slice 3).
  await request.put('/api/notifications/review-day', { data: { weekday: 5 } });
});

async function waitingOn(request: APIRequestContext, project: string, title: string, person: string, since: string) {
  const task = await addTask(request, project, { title });
  expect((await request.patch(`/api/tasks/${task.id}`, { data: { status: 'waiting', today: localISO(0) } })).ok()).toBeTruthy();
  const r = await request.put(`/api/tasks/${task.id}/waiting`, {
    data: { on: { person }, since, today: localISO(0) },
  });
  expect(r.ok()).toBeTruthy();
  return task;
}

test('the review lists who owes us, what is overdue and the week ahead', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}p ${stamp}`);
  const ada = await (
    await request.post('/api/people', { data: { display_name: `${MARK}Ada ${stamp}` } })
  ).json();
  const old = await waitingOn(request, project.id, `quote ${stamp}`, ada.id, localISO(-10));
  const young = await waitingOn(request, project.id, `nda ${stamp}`, ada.id, localISO(-2));
  const late = await addTask(request, project.id, { title: `send deck ${stamp}`, due_date: localISO(-3) });
  const soon = await addTask(request, project.id, { title: `draft ${stamp}`, due_date: localISO(4) });
  for (const [title, day, label] of [
    [`call ${stamp}`, localISO(2), 'call'],
    [`launch ${stamp}`, localISO(3), 'milestone'],
    [`too far ${stamp}`, localISO(9), null],
  ]) {
    const r = await request.post('/api/events', {
      data: { title, on_day: day, at_time: null, label, body: null, node_id: project.id },
    });
    expect(r.ok()).toBeTruthy();
  }

  await page.goto('/');
  await expect(page.locator('main')).toBeVisible();
  await page.getByRole('button', { name: /Review$/ }).first().click();
  await expect(page).toHaveURL(/\/review$/);

  // They owe: Ada, with the old task only; the young one is counted.
  const owed = page.getByTestId('review-they-owe');
  const party = owed.getByTestId('review-party').filter({ hasText: ada.display_name });
  await expect(party.getByTestId('review-task')).toHaveCount(1);
  await expect(party.locator(`[data-task-id="${old.id}"]`)).toContainText('10 days');
  await expect(owed.locator(`[data-task-id="${young.id}"]`)).toHaveCount(0);
  await expect(owed.getByTestId('review-they-owe-rest')).toContainText('waiting less than 7 days');

  // We owe, overdue.
  const overdue = page.getByTestId('review-overdue').locator(`[data-task-id="${late.id}"]`);
  await expect(overdue).toContainText(`send deck ${stamp}`);
  await expect(overdue.getByRole('link', { name: `send deck ${stamp}` })).toHaveAttribute(
    'href',
    `/nodes/${project.id}?task=${late.id}`,
  );

  // Next week: the call, the milestone, the task due; not day 9.
  const ahead = page.getByTestId('review-ahead');
  await expect(ahead.getByTestId('review-event').filter({ hasText: `call ${stamp}` })).toBeVisible();
  await expect(
    ahead.locator('[data-testid="review-event"][data-milestone="true"]').filter({ hasText: `launch ${stamp}` }),
  ).toBeVisible();
  await expect(ahead.locator(`[data-task-id="${soon.id}"]`)).toBeVisible();
  await expect(ahead.getByText(`too far ${stamp}`)).toHaveCount(0);
  await expect(ahead.getByTestId('review-prep').filter({ hasText: project.title })).toHaveAttribute(
    'href',
    `/nodes/${project.id}/prep`,
  );

  // The quiet review is here too.
  await expect(page.getByTestId('review-quiet')).toBeVisible();
});

// #485: parking a project takes its tasks out of the review; its events
// still take place.
test('a parked project has no tasks in the review, and keeps its events', async ({ page, request }) => {
  const stamp = Date.now();
  const parked = await createProject(request, `${MARK}parked ${stamp}`);
  const active = await createProject(request, `${MARK}active ${stamp}`);
  const ada = await (
    await request.post('/api/people', { data: { display_name: `${MARK}Ada ${stamp}` } })
  ).json();
  const owedParked = await waitingOn(request, parked.id, `quote ${stamp}`, ada.id, localISO(-10));
  const owedActive = await waitingOn(request, active.id, `nda ${stamp}`, ada.id, localISO(-10));
  const dueParked = await addTask(request, parked.id, { title: `draft ${stamp}`, due_date: localISO(4) });
  const dueActive = await addTask(request, active.id, { title: `deck ${stamp}`, due_date: localISO(4) });
  const made = await request.post('/api/events', {
    data: { title: `call ${stamp}`, on_day: localISO(2), at_time: null, label: 'call', body: null, node_id: parked.id },
  });
  expect(made.ok()).toBeTruthy();
  const put = await request.put(`/api/nodes/${parked.id}/project-state`, { data: { state: 'parked' } });
  expect(put.ok()).toBeTruthy();

  await page.goto('/review');
  const owed = page.getByTestId('review-they-owe');
  await expect(owed.locator(`[data-task-id="${owedActive.id}"]`)).toBeVisible();
  await expect(owed.locator(`[data-task-id="${owedParked.id}"]`)).toHaveCount(0);
  const ahead = page.getByTestId('review-ahead');
  await expect(ahead.locator(`[data-task-id="${dueActive.id}"]`)).toBeVisible();
  await expect(ahead.locator(`[data-task-id="${dueParked.id}"]`)).toHaveCount(0);
  await expect(ahead.getByTestId('review-event').filter({ hasText: `call ${stamp}` })).toBeVisible();
});

test('a failed read of the tasks leaves the week ahead on screen', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}p ${stamp}`);
  await request.post('/api/events', {
    data: { title: `call ${stamp}`, on_day: localISO(1), at_time: null, label: 'call', body: null, node_id: project.id },
  });
  const failing = (url: URL) => url.pathname === '/api/tasks/all';
  const fail = (route: import('@playwright/test').Route) => route.fulfill({ status: 500, body: '{}' });
  await page.route(failing, fail);
  await page.goto('/review');
  await expect(page.getByRole('alert').filter({ hasText: 'your tasks' })).toBeVisible();
  await expect(page.getByTestId('review-ahead').getByText(`call ${stamp}`)).toBeVisible();
  await page.unroute(failing, fail);
});

test('a call not debriefed is listed until it is debriefed or marked', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}p ${stamp}`);
  const made: Record<string, string> = {};
  for (const [title, day, label] of [
    [`talked ${stamp}`, localISO(-3), 'call'],
    [`skip ${stamp}`, localISO(-2), 'call'],
    [`launch ${stamp}`, localISO(-1), 'milestone'],
    [`ancient ${stamp}`, localISO(-20), 'call'],
  ]) {
    const r = await request.post('/api/events', {
      data: { title, on_day: day, at_time: null, label, body: null, node_id: project.id },
    });
    expect(r.ok()).toBeTruthy();
    made[title as string] = (await r.json()).id;
  }

  await page.goto('/review');
  const calls = page.getByTestId('review-calls');
  const row = (t: string) => calls.locator(`[data-event-id="${made[t]}"]`);
  await expect(row(`talked ${stamp}`)).toBeVisible();
  await expect(row(`skip ${stamp}`)).toBeVisible();
  // Milestones and calls older than two weeks are not asked about.
  await expect(row(`launch ${stamp}`)).toHaveCount(0);
  await expect(row(`ancient ${stamp}`)).toHaveCount(0);

  // "No debrief needed" takes it off, Undo puts it back.
  await row(`skip ${stamp}`).getByRole('button', { name: `No debrief needed for skip ${stamp}` }).click();
  await expect(row(`skip ${stamp}`)).toHaveCount(0);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(row(`skip ${stamp}`)).toBeVisible();
  await row(`skip ${stamp}`).getByRole('button', { name: `No debrief needed for skip ${stamp}` }).click();
  await expect(row(`skip ${stamp}`)).toHaveCount(0);

  // A debrief saved here takes the call off.
  await row(`talked ${stamp}`).getByRole('button', { name: `Debrief talked ${stamp}` }).click();
  const dialog = page.getByRole('dialog', { name: 'Debrief' });
  await dialog.getByRole('textbox', { name: 'What was said' }).fill('All agreed.');
  await dialog.getByTestId('debrief-save').click();
  await expect(dialog).toHaveCount(0);
  await expect(row(`talked ${stamp}`)).toHaveCount(0);

  // Both stay off after a reload: the server holds them.
  await page.reload();
  await expect(page.getByTestId('review-calls')).toBeVisible();
  await expect(row(`talked ${stamp}`)).toHaveCount(0);
  await expect(row(`skip ${stamp}`)).toHaveCount(0);
  const ev = await (await request.get(`/api/events/${made[`talked ${stamp}`]}`)).json();
  expect([ev.debriefed, ev.no_debrief_needed]).toEqual([true, false]);
});

test('the bell asks for the review on the chosen day until Reviewed', async ({ page, request }) => {
  // The browser's own weekday, 1 (Monday) to 7 (Sunday).
  await page.goto('/review');
  await expect(page.locator('main')).toBeVisible();
  const weekday = await page.evaluate(() => ((new Date().getDay() + 6) % 7) + 1);
  const day = page.getByTestId('review-day');
  await expect(day).toBeVisible();
  await day.selectOption(String(weekday));
  await expect
    .poll(async () => (await (await request.get('/api/notifications/review-day')).json()).weekday)
    .toBe(weekday);

  const reviewItem = async () =>
    ((await (await request.get(`/api/notifications?today=${localISO(0)}`)).json()).items as {
      kind: string;
    }[]).filter((n) => n.kind === 'weekly_review');
  // "Reviewed" lasts the week in this shared database: a retry may find
  // it done already, and then nothing is offered.
  if ((await reviewItem()).length === 0) {
    await expect(page.getByTestId('review-done')).toHaveCount(0);
    return;
  }
  await page.getByTestId('notification-bell').click();
  const panel = page.getByTestId('notification-panel');
  await expect(panel.getByTestId('notification').filter({ hasText: 'Your weekly review' })).toBeVisible();
  await page.keyboard.press('Escape');

  await page.getByTestId('review-done').click();
  await expect(page.getByTestId('review-done')).toHaveCount(0);
  expect(await reviewItem()).toEqual([]);
});

