import { test, expect, createNode, type APIRequestContext, type Page } from './fixtures';

/**
 * Deleting saved versions (2026-12-25): text taken out of a node stayed
 * readable in its Versions section.
 */

type Version = { id: string; body: string; is_current?: boolean };

async function versionsOf(request: APIRequestContext, id: string): Promise<Version[]> {
  const answer = await request.get(`/api/nodes/${id}/versions?limit=50`);
  expect(answer.ok()).toBeTruthy();
  return answer.json();
}

async function save(request: APIRequestContext, id: string, bodies: string[]) {
  for (const body of bodies) {
    expect((await request.put(`/api/nodes/${id}`, { data: { body } })).ok()).toBeTruthy();
  }
}

async function openVersions(page: Page, id: string) {
  await page.goto(`/nodes/${id}`);
  const section = page.getByTestId('node-versions');
  await expect(section).toBeVisible({ timeout: 15_000 });
  await section.getByRole('button', { name: /Versions/ }).click();
  await expect(section.getByTestId('version-row').first()).toBeVisible();
  return section;
}

test('a version shows its text and is deleted for good, never the current one', async ({
  page,
  request,
}) => {
  const node = await createNode(request, `e2e vd one ${Date.now()}`);
  try {
    await save(request, node.id, ['pw <b>hunter2</b>', 'middle', 'clean']);
    const section = await openVersions(page, node.id);
    const rows = section.getByTestId('version-row');
    await expect(rows).toHaveCount(3);
    await expect(rows.nth(0)).toContainText('Current version');
    await expect(rows.nth(0).getByRole('button', { name: /^Delete/ })).toHaveCount(0);

    const old = rows.nth(2);
    await old.getByRole('button', { name: /^Show the text/ }).click();
    // The words as saved, not rendered.
    await expect(old.getByTestId('version-text')).toHaveText('pw <b>hunter2</b>');

    // Backing out deletes nothing.
    await old.getByRole('button', { name: /^Delete the version/ }).click();
    const confirm = section.getByRole('group', { name: 'Confirm delete', exact: true });
    await page.keyboard.press('Escape');
    await expect(confirm).toHaveCount(0);
    expect(await versionsOf(request, node.id)).toHaveLength(3);

    await old.getByRole('button', { name: /^Delete the version/ }).click();
    await confirm.getByRole('button', { name: 'Delete' }).click();
    await expect(page.getByText('Version deleted.')).toBeVisible();
    await expect(rows).toHaveCount(2);
    await expect(section.getByText('hunter2')).toHaveCount(0);
    expect((await versionsOf(request, node.id)).map((v) => v.body)).toEqual(['clean', 'middle']);

    // Activity says so, without the words.
    const audit = await (await request.get(`/api/nodes/${node.id}/activity?scope=audit`)).text();
    expect(audit).toContain('versions_deleted');
    expect(audit).not.toContain('hunter2');
    await page.getByTestId('node-activity').getByRole('button', { name: /Activity/ }).click();
    await expect(page.getByTestId('node-activity')).toContainText('1 version, saved');
  } finally {
    await request.delete(`/api/nodes/${node.id}`);
  }
});

test('all old versions go in one step, past the first page', async ({ page, request }) => {
  const node = await createNode(request, `e2e vd all ${Date.now()}`);
  try {
    await save(request, node.id, Array.from({ length: 23 }, (_, i) => `text ${i}`));
    const section = await openVersions(page, node.id);
    const rows = section.getByTestId('version-row');
    await expect(rows).toHaveCount(20);
    await section.getByRole('button', { name: 'Show older versions' }).click();
    await expect(rows).toHaveCount(23);
    await expect(section.getByRole('button', { name: 'Show older versions' })).toHaveCount(0);

    // Saved after the list was read: it is newer than anything on screen.
    await save(request, node.id, ['unseen', 'text now']);
    await section.getByRole('button', { name: /^Delete all old versions/ }).click();
    await section
      .getByRole('group', { name: 'Confirm delete all' })
      .getByRole('button', { name: 'Delete all' })
      .click();
    await expect(page.getByText('Deleted 23 versions.')).toBeVisible();
    await expect(rows).toHaveCount(2);
    expect((await versionsOf(request, node.id)).map((v) => v.body)).toEqual(['text now', 'unseen']);
  } finally {
    await request.delete(`/api/nodes/${node.id}`);
  }
});

test('an editor of a shared node reads its versions and deletes none', async ({
  request,
  otherRequest,
}) => {
  const node = await createNode(otherRequest, `e2e vd shared ${Date.now()}`);
  try {
    await save(otherRequest, node.id, ['first', 'second']);
    const grant = await otherRequest.post(`/api/nodes/${node.id}/permissions`, {
      data: { subject_id: 'e2e-test-user', role: 'editor' },
    });
    expect(grant.ok()).toBeTruthy();
    const old = (await versionsOf(request, node.id))[1];
    for (const path of [`/${old.id}`, `?through=${old.id}`]) {
      const refused = await request.delete(`/api/nodes/${node.id}/versions${path}`);
      expect(refused.status()).toBe(403);
    }
    expect(await versionsOf(request, node.id)).toHaveLength(2);
  } finally {
    await otherRequest.delete(`/api/nodes/${node.id}`);
  }
});
