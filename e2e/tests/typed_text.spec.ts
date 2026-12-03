import { test, expect, type Page } from './fixtures';

/**
 * What a person types is sent in a request's body, never in its URL
 * (2026-12-03): a query string reaches the proxy's error log, the
 * browser's history and any cache keyed by URL. Each test types a word
 * no request may carry in its address, and checks a POST carried it.
 */

function watch(page: Page) {
  const urls: string[] = [];
  const bodies: string[] = [];
  page.on('request', (r) => {
    urls.push(decodeURIComponent(r.url()));
    if (r.method() === 'POST') bodies.push(r.postData() ?? '');
  });
  return { urls, bodies };
}

function expectOnlyInBodies(seen: { urls: string[]; bodies: string[] }, word: string) {
  expect(seen.urls.filter((u) => u.includes(word))).toEqual([]);
  expect(seen.bodies.some((b) => b.includes(word))).toBe(true);
}

test('the search box sends what is typed in a body', async ({ page }) => {
  const word = `typedsearch${Date.now()}`;
  await page.goto('/search');
  await expect(page.locator('main')).toBeVisible({ timeout: 15_000 });
  const seen = watch(page);
  const searched = page.waitForResponse(
    (r) => new URL(r.url()).pathname === '/api/search' && r.request().method() === 'POST',
  );
  const box = page.getByPlaceholder('Search… (Enter)');
  await box.fill(word);
  await box.press('Enter');
  await searched;
  // The header also asks for people with the same words.
  await expect.poll(() => seen.bodies.filter((b) => b.includes(word)).length).toBeGreaterThan(0);
  expectOnlyInBodies(seen, word);
});

test('the People filter sends what is typed in a body', async ({ page }) => {
  const word = `typedpeople${Date.now()}`;
  await page.goto('/people');
  await expect(page.locator('main')).toBeVisible({ timeout: 15_000 });
  const seen = watch(page);
  const asked = page.waitForResponse(
    (r) => new URL(r.url()).pathname === '/api/people/search' && r.request().method() === 'POST',
  );
  await page.getByPlaceholder('Search people…').fill(word);
  await asked;
  expectOnlyInBodies(seen, word);
});

test('the notes filter sends what is typed in a body', async ({ page }) => {
  const word = `typednotes${Date.now()}`;
  await page.goto('/notes');
  await expect(page.locator('main')).toBeVisible({ timeout: 15_000 });
  const seen = watch(page);
  const asked = page.waitForResponse(
    (r) =>
      new URL(r.url()).pathname === '/api/notes/feed' &&
      r.request().method() === 'POST' &&
      (r.request().postData() ?? '').includes(word),
  );
  await page.getByPlaceholder('Filter text…').fill(word);
  await asked;
  expectOnlyInBodies(seen, word);
});
