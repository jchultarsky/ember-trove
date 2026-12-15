import { test, expect, localISO, createProject, addTask, deleteNodesByPrefix } from './fixtures';
import type { APIRequestContext, Locator, Page } from '@playwright/test';

/**
 * In-app notifications (#433): the bell lists the reader's own day, worked
 * out when it is read. Other specs' data (Data health findings, events)
 * may be in the list too, so every assertion is scoped to this spec's rows.
 */

const MARK = 'e2e nt ';

async function wipe(request: APIRequestContext) {
  await deleteNodesByPrefix(request, MARK);
  const resp = await request.get(`/api/events?from=${localISO(-3)}&to=${localISO(3)}`);
  if (!resp.ok()) return;
  for (const e of (await resp.json()).events as { id: string; title: string }[]) {
    if (e.title.startsWith(MARK)) await request.delete(`/api/events/${e.id}`);
  }
}

test.beforeEach(async ({ request }) => wipe(request));
test.afterEach(async ({ request }) => wipe(request));

async function openBell(page: Page) {
  await page.getByTestId('notification-bell').click();
  const panel = page.getByTestId('notification-panel');
  await expect(panel).toBeVisible();
  await expectWhole(panel);
  return panel;
}

/**
 * #435: the panel was cut to a strip by the sidebar it was drawn in. A
 * clipped element is still "visible", and Playwright's click scrolls the
 * sidebar sideways to reach it, so neither caught it. Ask the page what is
 * under each corner instead, before anything is clicked.
 */
async function expectWhole(panel: Locator) {
  const corners = await panel.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const inset = 6;
    const points = [
      [r.left + inset, r.top + inset],
      [r.right - inset, r.top + inset],
      [r.left + inset, r.bottom - inset],
      [r.right - inset, r.bottom - inset],
    ];
    return {
      width: r.width,
      inWindow: r.left >= 0 && r.right <= window.innerWidth,
      hits: points.map(([x, y]) => el.contains(document.elementFromPoint(x, y))),
    };
  });
  expect(corners.width).toBeGreaterThan(250);
  expect(corners.inWindow).toBe(true);
  expect(corners.hits).toEqual([true, true, true, true]);
}

test('a task due today is in the bell, leads to its row, and is then read', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}project ${stamp}`);
  const task = await addTask(request, project.id, {
    title: `${MARK}send the invoice ${stamp}`,
    due_date: localISO(0),
  });
  // Due tomorrow: not today's.
  await addTask(request, project.id, { title: `${MARK}later ${stamp}`, due_date: localISO(1) });

  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await expect(page.getByTestId('notification-bell').getByTestId('notification-count')).toBeVisible();
  const panel = await openBell(page);
  const row = panel.getByTestId('notification').filter({ hasText: `send the invoice ${stamp}` });
  await expect(row).toHaveAttribute('data-tier', 'act');
  await expect(row).toHaveAttribute('data-read', 'false');
  await expect(row).toContainText(`Due today · ${MARK}project ${stamp}`);
  await expect(panel.getByTestId('notification').filter({ hasText: `later ${stamp}` })).toHaveCount(0);

  await row.getByRole('link').click();
  await expect(page).toHaveURL(new RegExp(`/nodes/${project.id}\\?task=${task.id}`));
  await expect(page.getByTestId('notification-panel')).toHaveCount(0);

  const again = await openBell(page);
  await expect(
    again.getByTestId('notification').filter({ hasText: `send the invoice ${stamp}` }),
  ).toHaveAttribute('data-read', 'true');
});

// #485: what is parked stays out of the day, and is back when it is active.
test('a parked project is not in the bell until it is active again', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}parked ${stamp}`);
  const title = `${MARK}renew ${stamp}`;
  await addTask(request, project.id, { title, due_date: localISO(0) });
  const told = async () => {
    const resp = await request.get(`/api/notifications?today=${localISO(0)}`);
    expect(resp.ok()).toBeTruthy();
    return (await resp.text()).includes(title);
  };
  const declare = async (state: string) =>
    expect(
      (await request.put(`/api/nodes/${project.id}/project-state`, { data: { state } })).ok(),
    ).toBeTruthy();

  expect(await told()).toBe(true);
  await declare('parked');
  expect(await told()).toBe(false);
  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  const panel = await openBell(page);
  await expect(panel.getByTestId('notification').filter({ hasText: title })).toHaveCount(0);
  await declare('active');
  expect(await told()).toBe(true);
});

test('dismiss takes an item off, mark all reads the rest, and Escape closes the panel', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const made = await request.post('/api/events', {
    data: { title: `${MARK}dentist ${stamp}`, on_day: localISO(0), at_time: '09:30' },
  });
  expect(made.ok(), await made.text()).toBeTruthy();
  const project = await createProject(request, `${MARK}chores ${stamp}`);
  await addTask(request, project.id, { title: `${MARK}water plants ${stamp}`, due_date: localISO(0) });

  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  const panel = await openBell(page);
  const dentist = panel.getByTestId('notification').filter({ hasText: `dentist ${stamp}` });
  await expect(dentist).toContainText('Today at 09:30');
  await dentist.getByRole('button', { name: `Dismiss ${MARK}dentist ${stamp}` }).click();
  await expect(dentist).toHaveCount(0);
  // The keyboard stays in the panel.
  await expect(panel).toBeFocused();

  await panel.getByRole('button', { name: 'Mark all as read' }).click();
  await expect(page.getByTestId('notification-bell').getByTestId('notification-count')).toHaveCount(0);
  await expect(
    panel.getByTestId('notification').filter({ hasText: `water plants ${stamp}` }),
  ).toHaveAttribute('data-read', 'true');

  await page.keyboard.press('Escape');
  await expect(page.getByTestId('notification-panel')).toHaveCount(0);
  await expect(page.getByTestId('notification-bell')).toBeFocused();

  // Read again from the server: the dismissed one stays gone.
  const list = await (await request.get(`/api/notifications?today=${localISO(0)}`)).json();
  const titles = (list.items as { title: string }[]).map((n) => n.title);
  expect(titles).not.toContain(`${MARK}dentist ${stamp}`);
  expect(titles).toContain(`${MARK}water plants ${stamp}`);
});

test('the panel is whole at phone width and with the sidebar collapsed (#435)', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}narrow ${stamp}`);
  await addTask(request, project.id, { title: `${MARK}call back ${stamp}`, due_date: localISO(0) });

  await page.setViewportSize({ width: 375, height: 740 });
  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await page.getByTestId('notification-bell-mobile').click();
  const panel = page.getByTestId('notification-panel');
  await expectWhole(panel);
  await expect(panel.getByTestId('notification').filter({ hasText: `call back ${stamp}` })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.locator('button[title="Collapse sidebar"]').click();
  try {
    await page.getByTestId('notification-bell').click();
    await expectWhole(panel);
    await page.keyboard.press('Escape');
    await expect(panel).toHaveCount(0);
  } finally {
    await page.locator('button[title="Expand sidebar"]').click();
  }
});
