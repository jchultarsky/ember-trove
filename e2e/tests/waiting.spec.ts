import {
  test,
  expect,
  createProject,
  addTask,
  tasksOf,
  deleteNodesByPrefix,
  shareNode,
  localISO,
} from './fixtures';
import type { APIRequestContext } from '@playwright/test';

/**
 * Who a Waiting task waits on, and since when (#455). The party is one of
 * the setter's own People or Companies; it is named to someone else only
 * while its owner can open the task's Project.
 */

// Projects, people and companies of this spec all hold this mark.
const MARK = 'e2e wt ';

async function wipe(request: APIRequestContext) {
  await deleteNodesByPrefix(request, MARK);
  const people: { id: string; display_name: string }[] = await (await request.get('/api/people')).json();
  for (const p of people.filter((p) => p.display_name.startsWith(MARK))) {
    await request.delete(`/api/people/${p.id}`);
  }
  const companies: { id: string; name: string }[] = await (await request.get('/api/companies')).json();
  for (const c of companies.filter((c) => c.name.startsWith(MARK))) {
    await request.delete(`/api/companies/${c.id}`);
  }
}

test.beforeEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});
test.afterEach(async ({ request, otherRequest, page }) => {
  await page.setExtraHTTPHeaders({});
  await wipe(request);
  await wipe(otherRequest);
});

const waiting = (task: string) => `/api/tasks/${task}/waiting`;

async function waitingTask(request: APIRequestContext, project: string, title: string, today: string) {
  const task = await addTask(request, project, { title });
  const r = await request.patch(`/api/tasks/${task.id}`, { data: { status: 'waiting', today } });
  expect(r.ok()).toBeTruthy();
  return task;
}

test('a task becomes Waiting on someone, and the row and the editor say since when', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}p ${stamp}`);
  const ada = await (
    await request.post('/api/people', { data: { display_name: `${MARK}Ada ${stamp}` } })
  ).json();
  const task = await waitingTask(request, project.id, `quote ${stamp}`, localISO(0));
  // Stamped with the day it became Waiting, and nobody named yet.
  expect(await (await request.get(waiting(task.id))).json()).toEqual({ since: localISO(0) });

  await page.goto(`/nodes/${project.id}`);
  const row = page.locator(`[data-task-id="${task.id}"]`);
  await expect(row.getByTestId('task-waiting')).toHaveText('since today');

  await row.getByRole('button', { name: 'Edit task' }).click();
  const section = row.getByTestId('task-waiting-section');
  const chooser = section.getByRole('combobox', { name: 'Waiting on' });
  await expect(chooser.locator('option', { hasText: ada.display_name })).toHaveCount(1);
  await chooser.selectOption({ label: ada.display_name });
  await section.getByTestId('waiting-since').fill(localISO(-12));
  await expect(section.getByTestId('waiting-age')).toHaveText('12 days');

  const told = await (await request.get(waiting(task.id))).json();
  expect(told).toEqual({
    since: localISO(-12),
    on: { kind: 'person', id: ada.id, name: ada.display_name },
  });
  const listed = (await tasksOf(request, project.id)) as unknown as { id: string; waiting?: unknown }[];
  expect(listed.find((t) => t.id === task.id)?.waiting).toEqual(told);

  // Leaving Waiting forgets it; coming back starts afresh.
  await request.patch(`/api/tasks/${task.id}`, { data: { status: 'open', today: localISO(0) } });
  await request.patch(`/api/tasks/${task.id}`, { data: { status: 'waiting', today: localISO(0) } });
  expect(await (await request.get(waiting(task.id))).json()).toEqual({ since: localISO(0) });
});

test('a party is only ever the setter’s own, and is named to a sharee only while shared', async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}shared ${stamp}`);
  const task = await waitingTask(request, project.id, `contract ${stamp}`, localISO(0));
  const acme = await (await otherRequest.post('/api/companies', { data: { name: `${MARK}Acme ${stamp}` } })).json();
  const mine = await (
    await request.post('/api/people', { data: { display_name: `${MARK}Bea ${stamp}` } })
  ).json();

  // Not shared: the other account can't touch the task at all.
  const body = { on: { company: acme.id }, since: localISO(-3), today: localISO(0) };
  expect((await otherRequest.put(waiting(task.id), { data: body })).status()).toBe(404);

  await shareNode(request, project.id, 'e2e-other-user', 'editor');
  // An editor can't name someone else's person.
  const foreign = { on: { person: mine.id }, since: localISO(-3), today: localISO(0) };
  expect((await otherRequest.put(waiting(task.id), { data: foreign })).status()).toBe(404);
  // Their own company, yes; they are told its id, the owner only its name.
  const set = await otherRequest.put(waiting(task.id), { data: body });
  expect(set.ok()).toBeTruthy();
  expect(await set.json()).toEqual({
    since: localISO(-3),
    on: { kind: 'company', id: acme.id, name: acme.name },
  });
  expect(await (await request.get(waiting(task.id))).json()).toEqual({
    since: localISO(-3),
    on: { kind: 'company', name: acme.name },
  });

  await page.goto(`/nodes/${project.id}`);
  const row = page.locator(`[data-task-id="${task.id}"]`);
  await expect(row.getByTestId('task-waiting')).toHaveText(`on ${acme.name} · 3 days`);

  // The share ends: the owner is no longer told whose company it was.
  const grants: { subject_id: string; id: string }[] = await (
    await request.get(`/api/nodes/${project.id}/permissions`)
  ).json();
  const theirs = grants.find((g) => g.subject_id === 'e2e-other-user');
  expect(theirs).toBeTruthy();
  await request.delete(`/api/nodes/${project.id}/permissions/${theirs!.id}`);
  expect(await (await request.get(waiting(task.id))).json()).toEqual({
    since: localISO(-3),
    on: { kind: 'someone' },
  });
  await page.reload();
  await expect(row.getByTestId('task-waiting')).toHaveText('on someone · 3 days');
});
