import {
  test,
  expect,
  addTask,
  createProject,
  deleteNodesByPrefix,
  localISO,
  tasksOf,
  type APIRequestContext,
} from './fixtures';

/**
 * #467: surface decisions and undated work.
 * - A "Decision needed" flag on an Open task pins it to My Day's
 *   Decisions zone, and nowhere else on My Day; leaving Open clears it.
 * - The Agenda lists tasks due on its later days.
 * - The weekly review ends with a sweep of open tasks with no date.
 * - A new task on a Project is offered its next milestone as a due date.
 */

const PREFIX = 'e2e dc ';
const MARK = 'e2e dc';

type Listed = { id: string; title: string; may_edit: boolean };

async function wipe(who: APIRequestContext) {
  await deleteNodesByPrefix(who, PREFIX);
  const list: { events: Listed[] } = await (
    await who.get(`/api/events?from=${localISO(-30)}&to=${localISO(30)}`)
  ).json();
  for (const e of list.events.filter((e) => e.title.includes(MARK) && e.may_edit)) {
    await who.delete(`/api/events/${e.id}`);
  }
}

test.beforeEach(async ({ request }) => wipe(request));
test.afterEach(async ({ request }) => wipe(request));

async function myDay(page: import('@playwright/test').Page) {
  await page.goto('/tasks/my-day');
  await expect(page.getByRole('heading', { name: 'My Day' })).toBeVisible();
}

test('a decision pins a task to My Day, and leaving Open clears it', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${PREFIX}project ${stamp}`);
  const task = await addTask(request, project.id, { title: `decide ${stamp}` });

  // Flagged in the editor on the Project page.
  await page.goto(`/nodes/${project.id}`);
  const row = page.locator(`[data-task-id="${task.id}"]`).first();
  await row.getByRole('button', { name: 'Edit task' }).click();
  await row.getByTestId('task-editor').getByTestId('decision-switch').check();
  await row.getByTestId('task-editor').getByRole('button', { name: 'Save' }).click();
  await expect(row.getByTestId('task-decision')).toBeVisible();

  // On My Day: in Decisions, not in the Backlog.
  await myDay(page);
  const decisions = page.getByTestId('zone-decisions');
  await expect(decisions.getByText(`decide ${stamp}`)).toBeVisible();
  await expect(page.getByTestId('zone-backlog').getByText(`decide ${stamp}`)).toHaveCount(0);

  // A task that is not Open can't carry the flag: Waiting clears it.
  const waiting = await request.patch(`/api/tasks/${task.id}`, {
    data: { status: 'waiting' },
  });
  expect(waiting.ok(), await waiting.text()).toBeTruthy();
  const refused = await request.patch(`/api/tasks/${task.id}`, { data: { decision: true } });
  expect(refused.status()).toBe(422);
  await myDay(page);
  await expect(page.getByTestId('zone-decisions')).toHaveCount(0);
});

test('the agenda lists a task due today or on a later day', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${PREFIX}agenda ${stamp}`);
  // Tomorrow is always in the window (today and three working days on).
  const task = await addTask(request, project.id, {
    title: `due tomorrow ${stamp}`,
    due_date: localISO(1),
  });
  await myDay(page);
  const row = page.getByTestId('agenda').locator(`[data-task-id="${task.id}"]`);
  await expect(row).toBeVisible();
  await expect(row).toContainText(`due tomorrow ${stamp}`);
  // Due today and in no focus list: no zone above shows it, so the
  // Agenda does, under Today (2026-12-22).
  const today = await addTask(request, project.id, {
    title: `due today ${stamp}`,
    due_date: localISO(0),
  });
  await myDay(page);
  const todays = page.locator(`[data-testid="agenda-day"][data-date="${localISO(0)}"]`);
  await expect(todays.locator(`[data-task-id="${today.id}"]`)).toBeVisible();
});

test('the review sweeps undated tasks: date, decide or keep', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${PREFIX}sweep ${stamp}`);
  const toDate = await addTask(request, project.id, { title: `to date ${stamp}` });
  const toDecide = await addTask(request, project.id, { title: `to decide ${stamp}` });
  const toKeep = await addTask(request, project.id, { title: `to keep ${stamp}` });

  await page.goto('/review');
  const sweep = page.getByTestId('review-undated');
  for (const t of [toDate, toDecide, toKeep]) {
    await expect(sweep.locator(`[data-undated-task="${t.id}"]`)).toBeVisible();
  }

  const dateRow = sweep.locator(`[data-undated-task="${toDate.id}"]`);
  await dateRow.getByTestId('undated-day').fill(localISO(10));
  await dateRow.getByRole('button', { name: `Date to date ${stamp}` }).click();
  await expect(dateRow).toHaveCount(0);

  await sweep
    .locator(`[data-undated-task="${toDecide.id}"]`)
    .getByRole('button', { name: `Mark to decide ${stamp} as a decision` })
    .click();
  await expect(sweep.locator(`[data-undated-task="${toDecide.id}"]`)).toHaveCount(0);

  await sweep
    .locator(`[data-undated-task="${toKeep.id}"]`)
    .getByRole('button', { name: `Keep to keep ${stamp} undated for four weeks` })
    .click();
  await expect(sweep.locator(`[data-undated-task="${toKeep.id}"]`)).toHaveCount(0);

  // What each did, on the server; and the keep holds across a reload.
  const tasks = await tasksOf(request, project.id);
  const byId = (id: string) => tasks.find((t) => t.id === id) as Record<string, unknown>;
  expect(byId(toDate.id).due_date).toBe(localISO(10));
  expect(byId(toDecide.id).decision_since).not.toBeNull();
  await page.reload();
  await expect(page.getByTestId('review-undated')).toBeVisible();
  await expect(page.locator(`[data-undated-task="${toKeep.id}"]`)).toHaveCount(0);
});

test('a new task is offered its Project’s next milestone as a due date', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${PREFIX}suggest ${stamp}`);
  const made = await request.post('/api/events', {
    data: {
      title: `launch ${MARK} ${stamp}`,
      on_day: localISO(5),
      label: 'milestone',
      node_id: project.id,
    },
  });
  expect(made.status(), await made.text()).toBe(201);

  await page.goto(`/nodes/${project.id}`);
  await page.locator('button[title="Add task"]').click();
  const form = page.getByTestId('new-task-form');
  const chip = form.getByTestId('due-suggestion');
  await expect(chip).toContainText(`launch ${MARK} ${stamp}`);
  await form.getByRole('textbox', { name: 'Task title' }).fill(`suggested ${stamp}`);
  await chip.click();
  await expect(chip).toHaveCount(0);
  await form.getByRole('textbox', { name: 'Task title' }).press('Enter');
  await expect
    .poll(async () =>
      (await tasksOf(request, project.id)).map((t) => (t as Record<string, unknown>).due_date),
    )
    .toEqual([localISO(5)]);
});
