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
 * The Project Plan (S12, #386; ONTOLOGY §10): what will happen on a
 * Project, in time order. Its events still to come, milestones among
 * them, and its tasks' due dates. A view: nothing is stored for it.
 */

/** Starts every Project's title here: the wipe goes by it. */
const NODE_PREFIX = 'e2e pl node ';
const MARK = 'e2e pl';

type Listed = { id: string; title: string; label: string | null };

async function addEvent(
  who: APIRequestContext,
  data: { title: string; on_day: string; node_id: string; at_time?: string; label?: string },
): Promise<Listed> {
  const made = await who.post('/api/events', { data });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

async function eventsOf(who: APIRequestContext, node: string): Promise<Listed[]> {
  const resp = await who.get(`/api/nodes/${node}/events`);
  expect(resp.ok(), await resp.text()).toBeTruthy();
  return (await resp.json()).events;
}

/** What the Plan lists, top to bottom: each row's kind and its words. */
async function listed(page: Page): Promise<string[]> {
  return page
    .getByTestId('node-plan')
    .getByTestId('plan-row')
    .evaluateAll((rows) =>
      rows.map((row) => {
        const kind = row.getAttribute('data-kind');
        const words =
          row.querySelector('[data-testid="event-title"]')?.textContent ??
          row.querySelector('[data-testid="plan-task"] button')?.textContent ??
          '';
        return `${kind}: ${words.trim()}`;
      }),
    );
}

test.beforeEach(async ({ request, otherRequest }) => {
  await deleteNodesByPrefix(request, NODE_PREFIX);
  await deleteNodesByPrefix(otherRequest, NODE_PREFIX);
});

test.afterEach(async ({ page, request, otherRequest }) => {
  await page.setExtraHTTPHeaders({});
  await deleteNodesByPrefix(request, NODE_PREFIX);
  await deleteNodesByPrefix(otherRequest, NODE_PREFIX);
});

test('a project’s plan: overdue tasks, then events, milestones and due dates in order', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const project = await createProject(request, `${NODE_PREFIX}${stamp}`);
  const late = await addTask(request, project.id, { title: `${MARK} late ${stamp}`, due_date: localISO(-3) });
  const draft = await addTask(request, project.id, { title: `${MARK} draft ${stamp}`, due_date: localISO(5) });
  await addTask(request, project.id, { title: `${MARK} after ${stamp}`, due_date: localISO(20) });
  await addTask(request, project.id, { title: `${MARK} someday ${stamp}` });
  const done = await addTask(request, project.id, { title: `${MARK} did ${stamp}`, due_date: localISO(5) });
  expect((await request.patch(`/api/tasks/${done.id}`, { data: { status: 'done' } })).ok()).toBeTruthy();
  await addEvent(request, { title: `${MARK} review ${stamp}`, on_day: localISO(5), at_time: '15:00', node_id: project.id });
  await addEvent(request, { title: `${MARK} kickoff ${stamp}`, on_day: localISO(-10), node_id: project.id });

  await page.goto(`/nodes/${project.id}`);
  const plan = page.getByTestId('node-plan');
  // The Plan stands in for the Events section on a Project.
  await expect(page.getByTestId('node-events')).toHaveCount(0);
  await expect(plan.getByTestId('plan-overdue-heading')).toHaveText('Overdue');
  await expect.poll(() => listed(page)).toEqual([
    `task: ${MARK} late ${stamp}`,
    `event: ${MARK} review ${stamp}`,
    `task: ${MARK} draft ${stamp}`,
    `task: ${MARK} after ${stamp}`,
  ]);
  // A task with no due date is counted, not placed; a past event is History's.
  await expect(plan.getByTestId('plan-undated')).toContainText('1 task has no due date');
  await expect(plan.getByTestId('earlier-events-note')).toContainText('1 event earlier');
  await expect(plan.getByText(`${MARK} did ${stamp}`)).toHaveCount(0);

  // A milestone is made on purpose, with the switch.
  const launch = `${MARK} launch ${stamp}`;
  await plan.getByRole('button', { name: 'Add an event or a milestone' }).click();
  const form = plan.getByTestId('event-form');
  await form.getByRole('textbox', { name: 'Title' }).fill(launch);
  await form.getByTestId('event-day').fill(localISO(7));
  const kind = form.getByRole('textbox', { name: 'Kind (optional)' });
  await kind.fill('party');
  await form.getByRole('checkbox', { name: 'Milestone' }).check();
  await expect(kind).toBeDisabled();
  await form.getByRole('button', { name: 'Add event' }).click();

  const milestone = plan.locator('[data-testid="plan-row"][data-kind="milestone"]');
  await expect(milestone).toHaveCount(1);
  await expect(milestone.getByTestId('event-title')).toHaveText(launch);
  await expect(milestone.getByTestId('event-label')).toContainText('milestone');
  // One late and one due before it: two still to do by then.
  await expect(milestone.getByTestId('milestone-due-by')).toContainText('2 tasks to do by then');
  expect((await eventsOf(request, project.id)).find((e) => e.title === launch)?.label).toBe('milestone');
  await expect.poll(() => listed(page)).toEqual([
    `task: ${MARK} late ${stamp}`,
    `event: ${MARK} review ${stamp}`,
    `task: ${MARK} draft ${stamp}`,
    `milestone: ${launch}`,
    `task: ${MARK} after ${stamp}`,
  ]);

  // Ticked in Tasks, a task leaves the Plan and the milestone's count,
  // with no reload: the two sections read one answer.
  await page.locator(`[data-task-id="${draft.id}"]`).locator('button[title="Toggle done"]').click();
  await expect(milestone.getByTestId('milestone-due-by')).toContainText('1 task to do by then');
  await expect(plan.locator(`[data-plan-task="${draft.id}"]`)).toHaveCount(0);
  await expect(plan.locator(`[data-plan-task="${late.id}"]`)).toHaveCount(1);

  // The Calendar says it is a milestone, in words.
  await page.goto('/tasks/calendar');
  const chip = page.getByTestId('calendar-event').filter({ hasText: launch });
  await expect(chip).toHaveAttribute('data-milestone', 'true');
  await expect(chip).toHaveAttribute('aria-label', new RegExp(`^Milestone: .*${stamp}`));
  const plain = page.getByTestId('calendar-event').filter({ hasText: `${MARK} review ${stamp}` });
  await expect(plain).toHaveAttribute('aria-label', /^Event: /);

  // Switched off, it is an event like any other, with no label.
  await page.goto(`/nodes/${project.id}`);
  await milestone.getByRole('button', { name: `Edit ${launch}` }).click();
  const editing = plan.getByTestId('event-form');
  await expect(editing.getByRole('checkbox', { name: 'Milestone' })).toBeChecked();
  await editing.getByRole('checkbox', { name: 'Milestone' }).uncheck();
  await editing.getByRole('button', { name: 'Save' }).click();
  await expect(milestone).toHaveCount(0);
  await expect(plan.getByTestId('milestone-due-by')).toHaveCount(0);
  expect((await eventsOf(request, project.id)).find((e) => e.title === launch)?.label).toBeNull();
});

test('an empty project says nothing is planned, and a phone shows a full plan without scrolling sideways', async ({
  page,
  request,
}) => {
  const stamp = `${Date.now()}`;
  const project = await createProject(request, `${NODE_PREFIX}${stamp}`);
  await page.goto(`/nodes/${project.id}`);
  const plan = page.getByTestId('node-plan');
  await expect(plan.getByTestId('plan-empty')).toBeVisible();
  await expect(plan.getByTestId('plan-list')).toHaveCount(0);

  const long = `${MARK} ${'a long title that goes on '.repeat(6)}${stamp}`;
  await addTask(request, project.id, { title: long, due_date: localISO(2) });
  await addTask(request, project.id, { title: `${MARK} late ${long}`, due_date: localISO(-2) });
  await addEvent(request, { title: long, on_day: localISO(2), at_time: '09:30', node_id: project.id, label: 'milestone' });
  await page.setViewportSize({ width: 375, height: 812 });
  await page.goto(`/nodes/${project.id}`);
  await expect(plan.getByTestId('plan-row')).toHaveCount(3);
  await page.waitForLoadState('networkidle');
  const main = page.locator('main');
  const over = await main.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(over, `the plan is ${over}px wider than the screen`).toBeLessThanOrEqual(1);
});

test('a viewer reads the plan and changes nothing in it', async ({ page, request, otherRequest }) => {
  const stamp = `${Date.now()}`;
  const theirs = await createProject(otherRequest, `${NODE_PREFIX}theirs ${stamp}`);
  await addTask(otherRequest, theirs.id, { title: `${MARK} ship ${stamp}`, due_date: localISO(3) });
  await addEvent(otherRequest, {
    title: `${MARK} launch ${stamp}`,
    on_day: localISO(6),
    node_id: theirs.id,
    label: 'Milestone',
  });
  await shareNode(otherRequest, theirs.id, E2E_SUBJECT, 'viewer');

  await page.goto(`/nodes/${theirs.id}`);
  const plan = page.getByTestId('node-plan');
  await expect.poll(() => listed(page)).toEqual([
    `task: ${MARK} ship ${stamp}`,
    `milestone: ${MARK} launch ${stamp}`,
  ]);
  await expect(plan.getByTestId('milestone-due-by')).toContainText('1 task to do by then');
  await expect(plan.getByRole('button', { name: 'Add an event or a milestone' })).toHaveCount(0);
  await expect(plan.getByRole('button', { name: /^(Edit|Delete) / })).toHaveCount(0);
});

test('each read of the plan fails on its own', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const project = await createProject(request, `${NODE_PREFIX}${stamp}`);
  await addTask(request, project.id, { title: `${MARK} ship ${stamp}`, due_date: localISO(3) });
  await addEvent(request, { title: `${MARK} review ${stamp}`, on_day: localISO(4), node_id: project.id });
  const plan = page.getByTestId('node-plan');

  // The tasks can't be read: the events stay, and the section says so.
  const tasksPath = `/api/nodes/${project.id}/tasks`;
  const isTasks = (url: URL) => url.pathname === tasksPath;
  await page.route(isTasks, (route) =>
    route.request().method() === 'GET' ? route.fulfill({ status: 500, body: '{}' }) : route.fallback(),
  );
  await page.goto(`/nodes/${project.id}`);
  await expect(plan.getByTestId('plan-tasks-failed')).toBeVisible();
  await expect.poll(() => listed(page)).toEqual([`event: ${MARK} review ${stamp}`]);
  await expect(plan.getByTestId('plan-empty')).toHaveCount(0);
  await page.unroute(isTasks);

  // The events can't be read: the due dates stay, and it is not "nothing planned".
  const eventsPath = `/api/nodes/${project.id}/events`;
  await page.route(
    (url) => url.pathname === eventsPath,
    (route) => route.fulfill({ status: 500, body: '{}' }),
  );
  await page.goto(`/nodes/${project.id}`);
  await expect(plan.getByRole('button', { name: 'Try again' })).toBeVisible();
  await expect.poll(() => listed(page)).toEqual([`task: ${MARK} ship ${stamp}`]);
  await expect(plan.getByTestId('plan-empty')).toHaveCount(0);
  await expect(plan.getByTestId('plan-tasks-failed')).toHaveCount(0);
});

test('the dashboard and Focus cards name the project’s next milestone, from the reader’s own today', async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = `${Date.now()}`;
  const title = `${NODE_PREFIX}${stamp}`;
  const project = await createProject(request, title);
  const bare = await createProject(request, `${NODE_PREFIX}bare ${stamp}`);
  await addEvent(request, { title: `${MARK} kickoff ${stamp}`, on_day: localISO(-5), node_id: project.id, label: 'milestone' });
  await addEvent(request, { title: `${MARK} review ${stamp}`, on_day: localISO(3), node_id: project.id });
  await addEvent(request, { title: `${MARK} beta ${stamp}`, on_day: localISO(6), node_id: project.id, label: 'Milestone' });
  await addEvent(request, { title: `${MARK} launch ${stamp}`, on_day: localISO(12), node_id: project.id, label: 'milestone' });
  // An event that is no milestone gives its project none.
  await addEvent(request, { title: `${MARK} chat ${stamp}`, on_day: localISO(2), node_id: bare.id });

  type Card = { node_id: string; next_milestone: { title: string; on_day: string; at_time: string | null } | null };
  const cards = async (who: APIRequestContext, query: string): Promise<Card[]> => {
    const resp = await who.get(`/api/dashboard/projects${query}`);
    expect(resp.ok(), await resp.text()).toBeTruthy();
    return resp.json();
  };
  const of = (all: Card[], id: string) => all.find((c) => c.node_id === id);

  // The API: the earliest milestone on the day named or after it, and
  // none at all when no day is named (the server never guesses one).
  expect(of(await cards(request, `?today=${localISO(0)}`), project.id)?.next_milestone).toEqual({
    title: `${MARK} beta ${stamp}`,
    on_day: localISO(6),
    at_time: null,
  });
  expect(of(await cards(request, `?today=${localISO(7)}`), project.id)?.next_milestone?.title).toBe(
    `${MARK} launch ${stamp}`,
  );
  expect(of(await cards(request, `?today=${localISO(13)}`), project.id)?.next_milestone).toBeNull();
  expect(of(await cards(request, ''), project.id)?.next_milestone).toBeNull();
  expect(of(await cards(request, `?today=${localISO(0)}`), bare.id)?.next_milestone).toBeNull();
  // Nobody else's dashboard holds it.
  expect(JSON.stringify(await cards(otherRequest, `?today=${localISO(0)}`))).not.toContain(stamp);

  // The page: one line on the card, in words.
  await page.goto('/dashboard');
  const card = page.getByTestId('project-groups').getByTestId('project-card').filter({ hasText: title });
  await expect(card).toHaveCount(1);
  const line = card.getByTestId('card-milestone');
  await expect(line.getByTestId('card-milestone-title')).toHaveText(`${MARK} beta ${stamp}`);
  await expect(line.getByTestId('card-milestone-when')).toContainText('in 6 days');
  await expect(line).toHaveAttribute('aria-label', new RegExp(`^Next milestone: .*beta ${stamp}, .*in 6 days$`));
  const other = page
    .getByTestId('project-groups')
    .getByTestId('project-card')
    .filter({ hasText: `${NODE_PREFIX}bare ${stamp}` });
  await expect(other).toHaveCount(1);
  await expect(other.getByTestId('card-milestone')).toHaveCount(0);

  // In Focus the card says the same.
  try {
    expect((await request.put(`/api/focus/${project.id}`, { data: {} })).ok()).toBeTruthy();
    await page.goto('/dashboard');
    const focused = page.getByTestId('focus-section').getByTestId('project-card').filter({ hasText: title });
    await expect(focused.getByTestId('card-milestone-title')).toHaveText(`${MARK} beta ${stamp}`);
  } finally {
    await request.delete(`/api/focus/${project.id}`);
  }
});
