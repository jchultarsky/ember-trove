import {
  test,
  expect,
  addTask,
  createProject,
  deleteNodesByPrefix,
  localISO,
  shareNode,
  E2E_SUBJECT,
  type APIRequestContext,
  type Page,
} from './fixtures';

/**
 * Mentions of people in task titles (#426, slice 1). Typing `@` in a task's
 * title lists the author's own People; a pick puts `@[name](person:id)` into
 * the title. A row names the person (a link for their owner); a token nobody
 * may be named for shows as `@label`, unresolved, and never as a raw token.
 *
 * Every person here has `MARK` in the name and every node starts with
 * `NODE`; `wipe` removes them for both identities before and after.
 */

const MARK = 'tmention';
const NODE = 'e2e tmention';
const newStamp = () => `${MARK}${Date.now()}`;

type Person = { id: string; display_name: string };
type Name = { person_id: string; display_name: string; mine: boolean };

const token = (p: Person) => `@[${p.display_name}](person:${p.id})`;

async function wipe(...identities: APIRequestContext[]) {
  for (const who of identities) {
    const people: Person[] = await (
      await who.post('/api/people/search', { data: { q: MARK, limit: 100 } })
    ).json();
    for (const p of people) await who.delete(`/api/people/${p.id}`);
    await deleteNodesByPrefix(who, NODE);
  }
}

test.beforeEach(async ({ request, otherRequest }) => wipe(request, otherRequest));
test.afterEach(async ({ request, otherRequest }) => wipe(request, otherRequest));

async function person(who: APIRequestContext, name: string): Promise<Person> {
  const made = await who.post('/api/people', { data: { display_name: name } });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

/** What `who` is told a task's title names. */
async function named(who: APIRequestContext, nodeId: string, taskId: string): Promise<Name[]> {
  const got = await who.get(`/api/nodes/${nodeId}/tasks`);
  expect(got.ok()).toBeTruthy();
  const rows = (await got.json()) as { id: string; mentions?: Name[] }[];
  return rows.find((t) => t.id === taskId)?.mentions ?? [];
}

async function gotoNode(page: Page, id: string) {
  await page.goto(`/nodes/${id}`);
  await expect(page.getByTestId('node-history')).toBeVisible({ timeout: 15_000 });
}

test('a new task picks a person with @ and its row names them', async ({ page, request }) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const project = await createProject(request, `${NODE} new ${stamp}`);

  await gotoNode(page, project.id);
  await page.locator('button[title="Add task"]').click();
  const box = page.getByTestId('new-task-form').getByRole('textbox', { name: 'Task title' });
  await box.click();
  await box.pressSequentially(`Call @Ada ${stamp.slice(0, -3)}`);
  const list = page.getByTestId('mention-picker');
  await expect(list.getByRole('option', { selected: true })).toContainText(ada.display_name);
  // Enter picks the person; the next Enter adds the task.
  await box.press('Enter');
  await expect(list).toHaveCount(0);
  await expect.poll(() => box.inputValue()).toContain(`Call ${token(ada)}`);
  await box.press('Enter');

  const row = page.getByTestId('node-tasks').locator('[data-task-id]').filter({ hasText: 'Call' });
  await expect(row.locator('a.mention')).toHaveText(ada.display_name);
  await expect(row.locator('a.mention')).toHaveAttribute('href', `/people/${ada.id}`);
  await expect(row).not.toContainText('person:');

  const taskId = await row.getAttribute('data-task-id');
  expect(await named(request, project.id, taskId!)).toEqual([
    { person_id: ada.id, display_name: ada.display_name, mine: true },
  ]);
});

test('an edited title gains a mention, and the person page lists the task', async ({
  page,
  request,
}) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const project = await createProject(request, `${NODE} edit ${stamp}`);
  const task = await addTask(request, project.id, { title: 'Send the plan' });

  await gotoNode(page, project.id);
  const row = page.locator(`[data-task-id="${task.id}"]`);
  await row.getByRole('button', { name: 'Edit task' }).click();
  const box = row.getByTestId('task-editor').getByPlaceholder('Task title…');
  await box.press('End');
  await box.pressSequentially(` to @Ada ${stamp.slice(0, -3)}`);
  await expect(
    page.getByTestId('mention-picker').getByRole('option', { selected: true }),
  ).toContainText(ada.display_name);
  await box.press('Enter');
  await box.press('ControlOrMeta+Enter');

  await expect(row.locator('a.mention')).toHaveText(ada.display_name);
  await expect
    .poll(() => named(request, project.id, task.id))
    .toEqual([{ person_id: ada.id, display_name: ada.display_name, mine: true }]);

  const listed = await (await request.get(`/api/people/${ada.id}/mentions`)).json();
  expect(listed).toEqual([expect.objectContaining({ node_id: project.id, tasks: 1 })]);
});

test("a token someone else typed names nobody, and shows as @label", async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const project = await createProject(otherRequest, `${NODE} planted ${stamp}`);
  await shareNode(otherRequest, project.id, E2E_SUBJECT, 'editor');
  // The other identity types a token with the id of this one's person.
  const task = await addTask(otherRequest, project.id, { title: `Call ${token(ada)}` });

  expect(await named(request, project.id, task.id)).toEqual([]);
  expect(await named(otherRequest, project.id, task.id)).toEqual([]);

  await gotoNode(page, project.id);
  const row = page.locator(`[data-task-id="${task.id}"]`);
  await expect(row.locator('.mention-unresolved')).toHaveText(`@${ada.display_name}`);
  await expect(row.locator('a.mention')).toHaveCount(0);
  await expect(row).not.toContainText('person:');
});

test('My Day and the bell name the person in a title', async ({ page, request }) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const project = await createProject(request, `${NODE} day ${stamp}`);
  const task = await addTask(request, project.id, {
    title: `Ring ${token(ada)}`,
    due_date: localISO(0),
    focus_date: localISO(0),
  });

  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  const row = page.getByTestId('zone-today').locator(`[data-task-id="${task.id}"]`);
  await expect(row.locator('a.mention')).toHaveText(ada.display_name);

  await page.getByTestId('notification-bell').click();
  const line = page
    .getByTestId('notification-panel')
    .getByTestId('notification')
    .filter({ hasText: `Ring ${ada.display_name}` });
  await expect(line).toBeVisible();
  await expect(line).not.toContainText('person:');
});
