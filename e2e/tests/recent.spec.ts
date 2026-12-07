import { test, expect, createNode, deleteNodesByPrefix, E2E_SUBJECT } from './fixtures';

/**
 * The Recent list is kept for the account (#422): a node created or opened
 * is on it for every device, with its current title, and a browser's old
 * localStorage list is sent once and then removed.
 */

const MARK = 'e2e rc ';

async function recentIds(request: import('@playwright/test').APIRequestContext) {
  const resp = await request.get('/api/recent');
  expect(resp.ok()).toBeTruthy();
  return ((await resp.json()) as { node_id: string; title: string }[]).map((e) => e.node_id);
}

test.beforeEach(async ({ request, otherRequest }) => {
  await deleteNodesByPrefix(request, MARK);
  await deleteNodesByPrefix(otherRequest, MARK);
});
test.afterEach(async ({ request, otherRequest }) => {
  await deleteNodesByPrefix(request, MARK);
  await deleteNodesByPrefix(otherRequest, MARK);
});

test('a node created is on the account list and in the sidebar', async ({ page, request }) => {
  const node = await createNode(request, `${MARK}created ${Date.now()}`);
  expect((await recentIds(request))[0]).toBe(node.id);

  await page.goto('/tasks/my-day');
  const recent = page.getByTestId('recent-section');
  await expect(recent.getByRole('button', { name: node.title })).toBeVisible();
});

test('opening a node puts it first, and the list shows its current title', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const first = await createNode(request, `${MARK}first ${stamp}`);
  const second = await createNode(request, `${MARK}second ${stamp}`);
  expect((await recentIds(request))[0]).toBe(second.id);

  await page.goto(`/nodes/${first.id}`);
  await expect(page.getByRole('heading', { name: first.title })).toBeVisible();
  await expect.poll(async () => (await recentIds(request))[0]).toBe(first.id);

  const renamed = `${MARK}renamed ${stamp}`;
  const put = await request.put(`/api/nodes/${first.id}`, { data: { title: renamed } });
  expect(put.ok()).toBeTruthy();
  await page.goto('/tasks/my-day');
  const recent = page.getByTestId('recent-section');
  await expect(recent.getByRole('button', { name: renamed })).toBeVisible();
  await expect(recent.getByRole('button', { name: first.title, exact: true })).toHaveCount(0);
});

test("a browser's old list is sent once, without what its reader can't open", async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = Date.now();
  const mine = await createNode(request, `${MARK}old mine ${stamp}`);
  const theirs = await createNode(otherRequest, `${MARK}old theirs ${stamp}`);
  // Something newer on the account list: the seed goes behind it.
  const newer = await createNode(request, `${MARK}newer ${stamp}`);

  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await page.evaluate(
    ([subject, ids]) => {
      localStorage.setItem('ember_trove_last_subject', subject);
      localStorage.setItem(
        'ember_trove_recent',
        JSON.stringify(ids.map((id) => ({ id, title: 'old', icon: 'article' }))),
      );
    },
    [E2E_SUBJECT, [theirs.id, mine.id]] as const,
  );
  await page.reload();
  await expect(page.locator('main')).toBeVisible();

  await expect
    .poll(() => page.evaluate(() => localStorage.getItem('ember_trove_recent')))
    .toBeNull();
  const ids = await recentIds(request);
  expect(ids).not.toContain(theirs.id);
  expect(ids.indexOf(newer.id)).toBeLessThan(ids.indexOf(mine.id));
  expect(ids).toContain(mine.id);
});

test('no list is answered to a stranger: the other account has its own', async ({
  request,
  otherRequest,
}) => {
  const node = await createNode(request, `${MARK}private ${Date.now()}`);
  expect(await recentIds(otherRequest)).not.toContain(node.id);
  // Recording someone else's node is refused before anything is written.
  const put = await otherRequest.put(`/api/recent/${node.id}`);
  expect(put.status()).toBe(403);
  expect(await recentIds(otherRequest)).not.toContain(node.id);
});
