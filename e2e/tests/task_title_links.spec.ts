import { test, expect, createProject, addTask, tasksOf, deleteNodesByPrefix, localISO } from './fixtures';

/**
 * Links in task titles (#445): `[text](url)` is a link even when it
 * arrived escaped (`\[text\](url)`, as tools that copy Markdown write
 * it: every link title in production was stored that way), and so is a
 * bare address. Each opens in a new tab, and a click on it in My Day
 * does not also take the reader to the task's project.
 */

const PREFIX = 'e2e tlink ';

test.beforeEach(async ({ request }) => deleteNodesByPrefix(request, PREFIX));
test.afterEach(async ({ request }) => deleteNodesByPrefix(request, PREFIX));

const ADDRESS = 'https://example.com/book/abc123';

test('a bare address in a task title is a link, on the project page and in My Day', async ({
  page,
  request,
}) => {
  const p = await createProject(request, `${PREFIX}${Date.now()}`);
  const task = await addTask(request, p.id, {
    title: `Reschedule via ${ADDRESS}.`,
    focus_date: localISO(0),
  });

  // The project page.
  await page.goto(`/nodes/${p.id}`);
  const row = page.locator(`[data-task-id="${task.id}"]`).first();
  const link = row.getByRole('link', { name: ADDRESS });
  await expect(link).toHaveAttribute('href', ADDRESS);
  await expect(link).toHaveAttribute('target', '_blank');
  await expect(link).toHaveAttribute('rel', 'noopener noreferrer');
  // The full stop after it is the sentence's, not the address's.
  await expect(row).toContainText(`${ADDRESS}.`);

  // My Day: the click opens the address in a new tab, and the page stays.
  await page.goto('/tasks/my-day');
  const today = page.getByTestId('zone-today').locator(`[data-task-id="${task.id}"]`);
  const inDay = today.getByRole('link', { name: ADDRESS });
  await expect(inDay).toBeVisible();
  // Don't really leave for the address: answer it here.
  await page.context().route(`${ADDRESS}*`, (route) =>
    route.fulfill({ status: 200, contentType: 'text/html', body: '<p>booked</p>' }),
  );
  const [opened] = await Promise.all([page.context().waitForEvent('page'), inDay.click()]);
  expect(opened.url()).toBe(ADDRESS);
  await opened.close();
  expect(new URL(page.url()).pathname).toBe('/tasks/my-day');
});

test('a link written in Markdown shows its words, even when it was pasted escaped', async ({
  page,
  request,
}) => {
  const p = await createProject(request, `${PREFIX}written ${Date.now()}`);
  const plain = await addTask(request, p.id, { title: `Pay via [the portal](${ADDRESS}) today` });
  const escaped = await addTask(request, p.id, {
    title: `Reschedule via \\[the booking page\\](${ADDRESS})`,
  });
  await page.goto(`/nodes/${p.id}`);
  for (const [task, words] of [
    [plain, 'the portal'],
    [escaped, 'the booking page'],
  ] as const) {
    const row = page.locator(`[data-task-id="${task.id}"]`).first();
    const link = row.getByRole('link', { name: words, exact: true });
    await expect(link).toHaveAttribute('href', ADDRESS);
    await expect(link).toHaveAttribute('target', '_blank');
    // The syntax itself is not on screen.
    await expect(row).not.toContainText('](');
    await expect(row).not.toContainText('\\[');
  }
  // The stored title is as it was: nothing is rewritten.
  const stored = (await tasksOf(request, p.id)).find((t: { id: string }) => t.id === escaped.id);
  expect(stored.title).toBe(`Reschedule via \\[the booking page\\](${ADDRESS})`);
});
