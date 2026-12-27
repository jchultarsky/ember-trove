import type { APIRequestContext, Page } from '@playwright/test';
import { test, expect } from './fixtures';

/**
 * Favorites move to the top or the bottom of their group in one step
 * (#473), and one place at a time as before. The order is the server's
 * after a reload.
 */

const MARK = 'e2e fv ';

type Fav = { id: string; label: string; url: string | null };

async function favorites(request: APIRequestContext): Promise<Fav[]> {
  const resp = await request.get('/api/favorites');
  expect(resp.ok()).toBeTruthy();
  return (await resp.json()) as Fav[];
}

/** This spec's web links, in the server's order. */
async function ours(request: APIRequestContext): Promise<string[]> {
  return (await favorites(request))
    .filter((f) => f.url !== null && f.label.startsWith(MARK))
    .map((f) => f.label);
}

async function wipe(request: APIRequestContext) {
  for (const f of await favorites(request)) {
    if (f.label.startsWith(MARK)) {
      const resp = await request.delete(`/api/favorites/${f.id}`);
      expect(resp.ok()).toBeTruthy();
    }
  }
}

/** Open the sidebar's Web Links group (it remembers being open). */
async function openWebLinks(page: Page) {
  const header = page.getByRole('button', { name: /Web Links/ });
  await expect(header).toBeVisible();
  if ((await header.getAttribute('aria-expanded')) !== 'true') {
    await header.click();
  }
  await expect(header).toHaveAttribute('aria-expanded', 'true');
}

/** This spec's rows as the sidebar shows them, top to bottom. */
async function shown(page: Page): Promise<string[]> {
  const labels = await page
    .getByTestId('favorite-row')
    .locator('[data-favorite-open]')
    .allInnerTexts();
  return labels.map((l) => l.trim()).filter((l) => l.startsWith(MARK));
}

test.beforeEach(async ({ request }) => wipe(request));
test.afterEach(async ({ request }) => wipe(request));

test('a favorite moves to the top in one step, and the order survives a reload', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const labels = ['a', 'b', 'c', 'd'].map((x) => `${MARK}${x} ${stamp}`);
  for (const [i, label] of labels.entries()) {
    const resp = await request.post('/api/favorites', {
      data: { url: `https://example.com/${stamp}/${i}`, label },
    });
    expect(resp.ok()).toBeTruthy();
  }
  const [a, b, c, d] = labels;
  expect(await ours(request)).toEqual([a, b, c, d]);

  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await openWebLinks(page);

  const row = (label: string) =>
    page.getByTestId('favorite-row').filter({ has: page.getByTitle(label, { exact: true }) });

  // The newest, at the bottom, goes to the top in one click.
  await row(d).hover();
  await row(d).getByRole('button', { name: `Move to top: ${d}` }).click();
  await expect.poll(() => shown(page)).toEqual([d, a, b, c]);
  await expect.poll(() => ours(request)).toEqual([d, a, b, c]);
  // The keyboard stays on the moved row (Move to top is now disabled).
  await expect(row(d).locator('[data-favorite-open]')).toBeFocused();

  // One place at a time is unchanged.
  await row(c).hover();
  await row(c).getByRole('button', { name: `Move up: ${c}` }).click();
  await expect.poll(() => ours(request)).toEqual([d, a, c, b]);

  // And to the bottom in one click.
  await row(d).hover();
  await row(d).getByRole('button', { name: `Move to bottom: ${d}` }).click();
  await expect.poll(() => ours(request)).toEqual([a, c, b, d]);

  await page.reload();
  await expect(page.locator('main')).toBeVisible();
  await openWebLinks(page);
  await expect.poll(() => shown(page)).toEqual([a, c, b, d]);
});

test('the move controls are reached from the keyboard', async ({ page, request }) => {
  const stamp = Date.now();
  const labels = ['a', 'b'].map((x) => `${MARK}k${x} ${stamp}`);
  for (const [i, label] of labels.entries()) {
    const resp = await request.post('/api/favorites', {
      data: { url: `https://example.com/${stamp}/k${i}`, label },
    });
    expect(resp.ok()).toBeTruthy();
  }
  const [a, b] = labels;

  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await openWebLinks(page);

  const rowB = page.getByTestId('favorite-row').filter({ has: page.getByTitle(b, { exact: true }) });
  await rowB.locator('[data-favorite-open]').focus();
  const top = rowB.getByRole('button', { name: `Move to top: ${b}` });
  await expect(top).toBeVisible();
  await top.focus();
  await page.keyboard.press('Enter');
  await expect.poll(() => ours(request)).toEqual([b, a]);
});

// Some sites refuse a visit that names a site they don't know (a firewall's
// admin page did), and no site needs to learn where this Trove is.
test('a favorite opens a site that is told nothing of Trove', async ({
  context,
  page,
  request,
}) => {
  const label = `${MARK}ref ${Date.now()}`;
  const resp = await request.post('/api/favorites', {
    data: { url: 'https://firewall.example.test/', label },
  });
  expect(resp.ok()).toBeTruthy();
  const referers: (string | undefined)[] = [];
  await context.route('https://firewall.example.test/**', async (route) => {
    referers.push((await route.request().allHeaders())['referer']);
    await route.fulfill({ status: 200, contentType: 'text/html', body: '<p>admin</p>' });
  });

  const app = await page.goto('/tasks/my-day');
  expect(app?.headers()['referrer-policy']).toBe('same-origin');
  await expect(page.locator('main')).toBeVisible();
  await openWebLinks(page);

  const opened = context.waitForEvent('page');
  await page
    .getByTestId('favorite-row')
    .filter({ has: page.getByTitle(label, { exact: true }) })
    .locator('[data-favorite-open]')
    .click();
  const site = await opened;
  await expect(site.getByText('admin')).toBeVisible();
  expect(referers[0]).toBeUndefined();
  expect(await site.evaluate(() => window.opener === null && document.referrer === '')).toBe(true);
  await site.close();
});
