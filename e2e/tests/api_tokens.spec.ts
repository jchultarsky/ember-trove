import { test, expect, type APIRequestContext, type Page } from './fixtures';

/**
 * Personal API tokens (#412): made on the page, shown once, used as a
 * bearer, refused outside its scope, revoked and deleted.
 *
 * A bearer value with the token prefix is checked before the e2e bypass,
 * so a call made with it runs as the token, not as the bypass identity.
 */

const SECRET = /^et_pat_[0-9a-f]{64}$/;

async function wipeTokens(request: APIRequestContext) {
  await request.post('/api/tokens/revoke-all');
  const list = await (await request.get('/api/tokens')).json();
  for (const t of list) await request.delete(`/api/tokens/${t.id}`);
}

test.beforeEach(async ({ request }) => wipeTokens(request));
test.afterEach(async ({ request }) => wipeTokens(request));

async function makeToken(page: Page, name: string): Promise<string> {
  await page.goto('/tokens');
  await expect(page.getByTestId('token-create')).toBeVisible({ timeout: 15_000 });
  await page.getByRole('textbox', { name: 'Name' }).fill(name);
  await page.getByRole('button', { name: 'Create token' }).click();
  const reveal = page.getByTestId('token-reveal');
  await expect(reveal).toBeVisible();
  const secret = (await reveal.getByTestId('token-secret').textContent()) ?? '';
  expect(secret).toMatch(SECRET);
  return secret;
}

function asToken(secret: string) {
  return { headers: { Authorization: `Bearer ${secret}` } };
}

test('a token is shown once, reads nodes and nothing else', async ({ page, request }) => {
  const secret = await makeToken(page, 'e2e tok reader');
  const reveal = page.getByTestId('token-reveal');
  // Done waits for the "stored it" box.
  const done = reveal.getByRole('button', { name: 'Done' });
  await expect(done).toHaveAttribute('aria-disabled', 'true');
  // aria-disabled, not disabled (it keeps the keyboard): a click does nothing.
  await done.click({ force: true });
  await expect(reveal).toBeVisible();
  await reveal.getByRole('checkbox', { name: /stored this token/ }).check();
  await done.click();
  await expect(reveal).toHaveCount(0);
  await expect(page.locator('body')).not.toContainText(secret.slice(7));

  const row = page.getByTestId('token-row').filter({ hasText: 'e2e tok reader' });
  await expect(row.getByTestId('token-status')).toHaveText('Active');
  await expect(row.getByTestId('token-prefix')).toHaveText(`${secret.slice(0, 13)}…`);
  await expect(row.getByTestId('token-last-used')).toHaveText('Never used');

  expect((await request.get('/api/nodes', asToken(secret))).status()).toBe(200);
  expect((await request.post('/api/search', { ...asToken(secret), data: { q: 'e2e' } })).status()).not.toBe(403);
  for (const [method, path] of [
    ['GET', '/api/people'],
    ['GET', '/api/export'],
    ['GET', '/api/tokens'],
    ['POST', '/api/nodes'],
  ] as const) {
    const resp = await request.fetch(path, { method, ...asToken(secret), data: {} });
    expect(resp.status(), `${method} ${path}`).toBe(403);
  }

  await page.reload();
  await expect(row.getByTestId('token-last-used')).toContainText('Last used');
});

test('a revoked token stops at once, and only then can its record go', async ({ page, request }) => {
  const secret = await makeToken(page, 'e2e tok revoke');
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();
  const row = page.getByTestId('token-row').filter({ hasText: 'e2e tok revoke' });
  await expect(row.getByRole('button', { name: 'Delete record' })).toHaveCount(0);

  await row.getByRole('button', { name: 'Revoke' }).click();
  await page.getByRole('group', { name: 'Confirm revoke' }).getByRole('button', { name: 'Revoke' }).click();
  await expect(row.getByTestId('token-status')).toHaveText('Revoked');

  const resp = await request.get('/api/nodes', asToken(secret));
  expect(resp.status()).toBe(401);
  expect(await resp.text()).toContain('token_revoked');

  await row.getByRole('button', { name: 'Delete record' }).click();
  await page
    .getByRole('group', { name: 'Confirm delete record' })
    .getByRole('button', { name: 'Delete record' })
    .click();
  await expect(row).toHaveCount(0);
});

test('revoke all stops every token', async ({ page, request }) => {
  const one = await makeToken(page, 'e2e tok one');
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();
  const two = await makeToken(page, 'e2e tok two');
  await page.getByTestId('token-reveal').getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Done' }).click();

  const danger = page.getByTestId('token-danger');
  await danger.getByRole('button', { name: 'Revoke all tokens' }).click();
  await danger.getByRole('group', { name: 'Confirm revoke all' }).getByRole('button', { name: 'Revoke all' }).click();
  await expect(page.getByTestId('token-status').filter({ hasText: 'Active' })).toHaveCount(0);
  for (const s of [one, two]) {
    expect((await request.get('/api/nodes', asToken(s))).status()).toBe(401);
  }
});

test('the sidebar links to the page', async ({ page }) => {
  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await page.getByRole('link', { name: 'API tokens' }).click();
  await expect(page).toHaveURL(/\/tokens$/);
  await expect(page.getByRole('heading', { name: 'API tokens' })).toBeVisible();
});
