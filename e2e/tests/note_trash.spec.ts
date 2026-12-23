import { test, expect, createProject } from './fixtures';
import type { APIRequestContext, Page } from '@playwright/test';

/**
 * Deleted notes (2026-12-23; ONTOLOGY §9.2): deleting a note leaves a line
 * in its node's History that never says what it said, and the Deleted notes
 * page brings it back.
 */

const PREFIX = 'e2e nt ';

async function wipe(request: APIRequestContext) {
  const hits: { id: string; title: string }[] = await (
    await request.post('/api/nodes/lookup', { data: { q: PREFIX.trim(), limit: 20 } })
  ).json();
  for (const n of hits.filter((n) => n.title.startsWith(PREFIX))) {
    await request.delete(`/api/nodes/${n.id}`);
  }
}

test.beforeEach(({ request }) => wipe(request));
test.afterEach(({ request }) => wipe(request));

const change = (page: Page, action: string) =>
  page.locator(`[data-testid="history-change"][data-action="${action}"]`);

test('a deleted note is in History without its words, and comes back from Deleted notes', async ({
  page,
  request,
}) => {
  const project = await createProject(request, `${PREFIX}${Date.now()}`);
  const body = 'e2e nt words that leave with the note';
  const made = await request.post(`/api/nodes/${project.id}/notes`, { data: { body } });
  expect(made.ok()).toBeTruthy();
  const { id } = await made.json();

  await page.goto(`/nodes/${project.id}`);
  const card = page.locator(`[data-testid="history-note"][data-note-id="${id}"]`);
  await card.getByRole('button', { name: 'Delete note' }).click();
  await expect(card).toHaveCount(0);
  await expect(change(page, 'note_deleted')).toHaveCount(1);
  await expect(change(page, 'note_deleted')).toContainText('deleted a note');
  await expect(page.getByTestId('history-list')).not.toContainText(body);
  const log = await (await request.get(`/api/nodes/${project.id}/activity`)).text();
  expect(log).toContain('note_deleted');
  expect(log).not.toContain(body);

  // From the Notes page's header to the trash.
  await page.goto('/notes');
  await page.getByRole('link', { name: 'Deleted notes' }).click();
  await expect(page).toHaveURL(/\/notes\/trash$/);
  const row = page.locator(`[data-testid="trashed-note"][data-note-id="${id}"]`);
  await expect(row).toContainText(body);
  await expect(row.getByRole('link', { name: project.title })).toBeVisible();
  await row.getByRole('button', { name: 'Restore' }).click();
  await expect(row).toHaveCount(0);
  await expect(page.getByText('Note restored.')).toBeVisible();

  await page.goto(`/nodes/${project.id}`);
  await expect(card).toContainText(body);
  await expect(change(page, 'note_deleted')).toHaveCount(1);
  await expect(change(page, 'note_restored')).toHaveCount(1);
});

test('a failed read of the trash says so, and an account sees only its own', async ({
  page,
  request,
  otherRequest,
}) => {
  const project = await createProject(request, `${PREFIX}own ${Date.now()}`);
  const { id } = await (
    await request.post(`/api/nodes/${project.id}/notes`, { data: { body: 'e2e nt mine alone' } })
  ).json();
  expect((await request.delete(`/api/notes/${id}`)).ok()).toBeTruthy();
  const listed = async (who: APIRequestContext) =>
    (await (await who.get('/api/notes/trash')).json()).notes.map((n: { id: string }) => n.id);
  expect(await listed(request)).toContain(id);
  expect(await listed(otherRequest)).not.toContain(id);

  await page.route('**/api/notes/trash', (route) => route.fulfill({ status: 500, json: { error: 'x' } }));
  await page.goto('/notes/trash');
  await expect(page.getByText(/your deleted notes/)).toBeVisible();
  await expect(page.getByText('No deleted notes.')).toHaveCount(0);
  await page.unroute('**/api/notes/trash');
  await page.getByRole('button', { name: /retry|try again/i }).click();
  await expect(page.locator(`[data-note-id="${id}"]`)).toBeVisible();
});
