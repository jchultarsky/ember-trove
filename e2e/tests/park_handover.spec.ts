import { test, expect } from './fixtures';
import type { APIRequestContext, Page, Route } from '@playwright/test';

/**
 * Readiness slice 1 (#443): parking asks for a handover note, the Brief,
 * and the dashboard offers to review the projects that have gone quiet.
 *
 * No API call can make a project quiet (nobody can date a touch in the
 * past), so the review is served to the page over real projects
 * (`serveQuiet`), and its Park and Keep go to the real API.
 */

const PREFIX = 'e2e park ';

async function project(request: APIRequestContext, title: string) {
  const resp = await request.post('/api/nodes', {
    data: { title, node_type: 'project', body: '', metadata: {}, status: 'draft' },
  });
  expect(resp.ok()).toBeTruthy();
  return resp.json();
}

async function stateOf(request: APIRequestContext, id: string): Promise<string> {
  return (await (await request.get(`/api/nodes/${id}`)).json()).project_state;
}

async function briefOf(request: APIRequestContext, id: string) {
  return (await request.get(`/api/nodes/${id}/brief`)).json();
}

async function wipe(request: APIRequestContext) {
  for (let round = 0; round < 5; round++) {
    const hits: { id: string; title: string }[] = await (
      await request.post('/api/nodes/lookup', { data: { q: PREFIX.trim(), limit: 20 } })
    ).json();
    const mine = hits.filter((n) => n.title.startsWith(PREFIX));
    if (mine.length === 0) break;
    for (const n of mine) await request.delete(`/api/nodes/${n.id}`);
  }
}

test.beforeEach(async ({ request }) => wipe(request));
test.afterEach(async ({ request }) => wipe(request));

const daysAgo = (n: number) => new Date(Date.now() - n * 86_400_000).toISOString();

/**
 * Serve `/api/dashboard/quiet` as the server would if `projects` had been
 * untouched for 90 days: those still active and not kept. A keep is sent
 * to the real API, and answered with the served list.
 */
async function serveQuiet(
  page: Page,
  request: APIRequestContext,
  projects: { id: string; title: string }[],
) {
  const kept = new Set<string>();
  const answer = async () => {
    const shown = [];
    for (const p of projects) {
      if (kept.has(p.id) || (await stateOf(request, p.id)) !== 'active') continue;
      shown.push({ node_id: p.id, title: p.title, last_touch: daysAgo(90), brief_updated_at: null });
    }
    return { projects: shown, after_days: 60 };
  };
  await page.route('**/api/dashboard/quiet', async (route: Route) =>
    route.fulfill({ json: await answer() }),
  );
  await page.route('**/api/dashboard/quiet/*/keep', async (route: Route) => {
    const real = await route.fetch();
    expect(real.ok(), 'the real keep').toBeTruthy();
    const id = new URL(route.request().url()).pathname.split('/').at(-2) ?? '';
    kept.add(id);
    await route.fulfill({ json: await answer() });
  });
}

test('parking from the chip asks for the Brief, saves it, then parks', async ({ page, request }) => {
  const p = await project(request, `${PREFIX}chip ${Date.now()}`);
  await page.goto(`/nodes/${p.id}`);
  const chip = page.getByTestId('project-state-chip');
  await expect(chip).toHaveAttribute('aria-disabled', 'false');

  // Cancel: nothing parked, nothing written.
  await chip.click();
  await page.getByTestId('project-state-option-parked').click();
  const dialog = page.getByRole('dialog', { name: 'Park this project' });
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(chip).toHaveAttribute('data-state', 'active');
  expect(await stateOf(request, p.id)).toBe('active');
  expect(await briefOf(request, p.id)).toBeNull();

  // Park with a note: the Brief is saved, and then the project is parked.
  await chip.click();
  await page.getByTestId('project-state-option-parked').click();
  await dialog.getByLabel('Pitch').fill('Waiting on the landlord; the quote is in the notes.');
  await dialog.getByRole('button', { name: 'Park', exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(chip).toHaveAttribute('data-state', 'parked');
  expect((await briefOf(request, p.id)).pitch).toBe(
    'Waiting on the landlord; the quote is in the notes.',
  );
  expect(await stateOf(request, p.id)).toBe('parked');
});

test('a Brief left as it was is not saved again', async ({ page, request }) => {
  const p = await project(request, `${PREFIX}unchanged ${Date.now()}`);
  const put = await request.put(`/api/nodes/${p.id}/brief`, { data: { pitch: 'As it stands.', points: [] } });
  expect(put.ok()).toBeTruthy();
  const before = (await briefOf(request, p.id)).updated_at;

  await page.goto(`/nodes/${p.id}`);
  const chip = page.getByTestId('project-state-chip');
  await expect(chip).toHaveAttribute('aria-disabled', 'false');
  await chip.click();
  await page.getByTestId('project-state-option-parked').click();
  const dialog = page.getByRole('dialog', { name: 'Park this project' });
  // The current Brief is in the form.
  await expect(dialog.getByLabel('Pitch')).toHaveValue('As it stands.');
  let saves = 0;
  await page.route(`**/api/nodes/${p.id}/brief`, (route) => {
    if (route.request().method() === 'PUT') saves++;
    return route.fallback();
  });
  await dialog.getByRole('button', { name: 'Park', exact: true }).click();
  await expect(chip).toHaveAttribute('data-state', 'parked');
  expect(saves).toBe(0);
  expect((await briefOf(request, p.id)).updated_at).toBe(before);
});

test('the dashboard reviews quiet projects: keep one, park one, park the rest', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const keep = await project(request, `${PREFIX}keep ${stamp}`);
  const one = await project(request, `${PREFIX}one ${stamp}`);
  const restA = await project(request, `${PREFIX}rest a ${stamp}`);
  const restB = await project(request, `${PREFIX}rest b ${stamp}`);
  await serveQuiet(page, request, [keep, one, restA, restB]);

  await page.goto('/dashboard');
  const review = page.getByTestId('quiet-review');
  await expect(review.getByTestId('quiet-notice')).toHaveText(
    '4 active projects have been quiet for 60 days.',
  );
  await review.getByTestId('quiet-toggle').click();
  const row = (title: string) => review.getByTestId('quiet-row').filter({ hasText: title });
  await expect(review.getByTestId('quiet-row')).toHaveCount(4);
  await expect(row(keep.title)).toContainText('No Brief');

  // Keep one active: it leaves the list, and stays active.
  await row(keep.title).getByRole('button', { name: `Keep ${keep.title} active` }).click();
  await expect(row(keep.title)).toHaveCount(0);
  await expect(review.getByTestId('quiet-notice')).toHaveText(
    '3 active projects have been quiet for 60 days.',
  );
  expect(await stateOf(request, keep.id)).toBe('active');

  // Park one through the dialog, without a note.
  await row(one.title).getByRole('button', { name: `Park ${one.title}` }).click();
  await page.getByRole('dialog', { name: 'Park this project' }).getByTestId('park-without-note').click();
  await expect(row(one.title)).toHaveCount(0);
  expect(await stateOf(request, one.id)).toBe('parked');

  // Park the rest, after a confirmation.
  // The list stays open across the dashboard's re-read.
  await expect(review.getByTestId('quiet-list')).toBeVisible();
  await review.getByTestId('quiet-park-all').click();
  const confirm = review.getByRole('group', { name: 'Confirm park all' });
  await expect(confirm).toContainText('Park all 2 without a handover note?');
  await confirm.getByRole('button', { name: 'Park all' }).click();
  await expect(review).toHaveCount(0);
  expect(await stateOf(request, restA.id)).toBe('parked');
  expect(await stateOf(request, restB.id)).toBe('parked');
  expect(await stateOf(request, keep.id)).toBe('active');
});
