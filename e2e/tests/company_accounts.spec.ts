import { test, expect, type APIRequestContext } from './fixtures';

/**
 * A company's account numbers (S10c, #376; ONTOLOGY §8.1, §14).
 *
 * - A number is encrypted at rest and is in no list: it is on the page
 *   only while its owner has asked to see it.
 * - Nothing of one is written to the device.
 * - Owner only: another account's company and number read as missing.
 *
 * The e2e stack sets a throwaway DATA_KEY (scripts/e2e.sh), so the
 * feature is on.
 */

type Company = { id: string; name: string };
type Account = { id: string; label: string; readable: boolean };

/** In every fixture's name, so a crashed attempt leaves nothing behind. */
const MARK = 'e2e ac';

async function wipe(who: APIRequestContext) {
  const all: Company[] = await (await who.get('/api/companies')).json();
  for (const c of all.filter((c) => c.name.includes(MARK))) {
    await who.delete(`/api/companies/${c.id}`);
  }
}

async function company(who: APIRequestContext, name: string): Promise<Company> {
  const made = await who.post('/api/companies', { data: { name } });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

async function account(who: APIRequestContext, c: Company, label: string, number: string): Promise<Account> {
  const made = await who.post(`/api/companies/${c.id}/accounts`, { data: { label, number } });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

const reveal = (who: APIRequestContext, c: Company, a: { id: string }) =>
  who.post(`/api/companies/${c.id}/accounts/${a.id}/reveal`);

test.beforeEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});
test.afterEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});

test('an account number is added, shown only when asked for, changed and removed', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const acme = await company(request, `${MARK} Acme ${stamp}`);
  const number = `ACC-${stamp}`;

  await page.goto(`/companies/${acme.id}`);
  const section = page.getByTestId('company-accounts');
  await expect(section.getByTestId('no-company-accounts')).toBeVisible();

  await section.getByRole('button', { name: 'Add an account number' }).click();
  const form = section.getByTestId('add-account-form');
  // Nothing typed: said, and nothing sent.
  await form.getByRole('button', { name: 'Add' }).click();
  await expect(form.getByRole('alert')).toContainText('label is required');
  await form.getByRole('textbox', { name: 'Label' }).fill('Customer no.');
  await form.getByRole('textbox', { name: 'Number' }).fill(number);
  await form.getByRole('button', { name: 'Add' }).click();

  const row = section.getByTestId('company-account-row');
  await expect(row).toHaveCount(1);
  await expect(form).toHaveCount(0);
  await expect(row.getByTestId('account-label')).toHaveText('Customer no.');
  // Hidden until asked for: the number is nowhere on the page.
  await expect(page.locator('body')).not.toContainText(number);

  await row.getByRole('button', { name: 'Show Customer no.' }).click();
  await expect(row.getByTestId('account-number')).toHaveText(number);
  await row.getByRole('button', { name: 'Hide Customer no.' }).click();
  await expect(page.locator('body')).not.toContainText(number);

  // A new label alone keeps the number.
  await row.getByRole('button', { name: 'Edit Customer no.' }).click();
  const edit = row.getByTestId('edit-account-form');
  await edit.getByRole('textbox', { name: 'Label' }).fill('Client id');
  await edit.getByRole('button', { name: 'Save' }).click();
  await expect(section.getByTestId('account-label')).toHaveText('Client id');
  await section.getByRole('button', { name: 'Show Client id' }).click();
  await expect(section.getByTestId('account-number')).toHaveText(number);

  // A new number replaces it, and is hidden again once saved.
  const changed = `NEW-${stamp}`;
  await section.getByRole('button', { name: 'Edit Client id' }).click();
  await section.getByRole('textbox', { name: 'New number' }).fill(changed);
  await section.getByRole('textbox', { name: 'New number' }).press('Enter');
  await expect(section.getByTestId('edit-account-form')).toHaveCount(0);
  await expect(page.locator('body')).not.toContainText(changed);
  await section.getByRole('button', { name: 'Show Client id' }).click();
  await expect(section.getByTestId('account-number')).toHaveText(changed);

  // SECURITY: nothing of a number was written to the device, shown or not.
  const kept = await page.evaluate(() => JSON.stringify({ ...localStorage }) + JSON.stringify({ ...sessionStorage }));
  expect(kept).not.toContain(number);
  expect(kept).not.toContain(changed);
  expect(page.url()).not.toContain(stamp);

  // Removing asks first; Cancel keeps it.
  await section.getByRole('button', { name: 'Remove Client id' }).click();
  const confirm = section.getByRole('group', { name: 'Confirm remove' });
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  await expect(section.getByTestId('company-account-row')).toHaveCount(1);
  await section.getByRole('button', { name: 'Remove Client id' }).click();
  await section.getByRole('group', { name: 'Confirm remove' }).getByRole('button', { name: 'Remove' }).click();
  await expect(section.getByTestId('no-company-accounts')).toBeVisible();
  const left: { accounts: Account[] } = await (await request.get(`/api/companies/${acme.id}/accounts`)).json();
  expect(left.accounts).toHaveLength(0);
});

test('a list that is read again shows no number until it is asked for', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const acme = await company(request, `${MARK} Acme ${stamp}`);
  await account(request, acme, 'Customer no.', `ACC-${stamp}`);

  await page.goto(`/companies/${acme.id}`);
  const section = page.getByTestId('company-accounts');
  await section.getByRole('button', { name: 'Show Customer no.' }).click();
  await expect(section.getByTestId('account-number')).toHaveText(`ACC-${stamp}`);

  // Adding a second one reads the list again, and makes the page read
  // the company again (its delete confirmation counts them). The
  // section stays, with the new row, and the number shown before is
  // hidden: a number is on the page only by its own request.
  await section.getByRole('button', { name: 'Add an account number' }).click();
  const form = section.getByTestId('add-account-form');
  await form.getByRole('textbox', { name: 'Label' }).fill('Second');
  await form.getByRole('textbox', { name: 'Number' }).fill(`TWO-${stamp}`);
  await form.getByRole('textbox', { name: 'Number' }).press('Enter');
  await expect(section.getByTestId('company-account-row')).toHaveCount(2);
  // A list that was read again shows no number until asked.
  await expect(page.locator('body')).not.toContainText(`ACC-${stamp}`);
  await expect(page.locator('body')).not.toContainText(`TWO-${stamp}`);
});

test('deleting a company says its account numbers go with it', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const acme = await company(request, `${MARK} Acme ${stamp}`);
  await account(request, acme, 'Customer no.', '1');
  await account(request, acme, 'Employee id', '2');

  await page.goto(`/companies/${acme.id}`);
  await page.getByTestId('company-card').getByRole('button', { name: 'Delete company' }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Confirm delete' });
  await expect(confirm.getByTestId('delete-details')).toContainText('its 2 account numbers');
  await confirm.getByRole('button', { name: 'Delete' }).click();
  await expect(page).toHaveURL(/\/companies$/);
});

test('a number is in no list, is answered uncached, and is its owner’s alone', async ({ request, otherRequest }) => {
  const stamp = `${Date.now()}`;
  const number = `ACC-${stamp}`;
  const mine = await company(request, `${MARK} Mine ${stamp}`);
  const theirs = await company(otherRequest, `${MARK} Theirs ${stamp}`);
  const made = await account(request, mine, 'Customer no.', number);
  const missing = '00000000-0000-4000-8000-000000000000';

  // The row a write answers, the list and the company itself: no number.
  expect(JSON.stringify(made)).not.toContain(number);
  const list = await request.get(`/api/companies/${mine.id}/accounts`);
  expect(await list.json()).toEqual({
    available: true,
    accounts: [{ id: made.id, label: 'Customer no.', readable: true, updated_at: expect.any(String) }],
  });
  const viewed = await (await request.get(`/api/companies/${mine.id}`)).text();
  expect(viewed).not.toContain(number);
  expect(JSON.parse(viewed).account_numbers).toBe(1);

  const shown = await reveal(request, mine, made);
  expect(shown.status()).toBe(200);
  expect(await shown.json()).toEqual({ number });
  expect(shown.headers()['cache-control']).toBe('no-store');

  // Someone else: my number reads exactly like a missing one, on every route.
  const gone = await reveal(otherRequest, mine, { id: missing });
  const foreign = await reveal(otherRequest, mine, made);
  expect(foreign.status()).toBe(404);
  expect(await foreign.json()).toEqual(await gone.json());
  expect((await otherRequest.get(`/api/companies/${mine.id}/accounts`)).status()).toBe(404);
  expect(
    (await otherRequest.put(`/api/companies/${mine.id}/accounts/${made.id}`, { data: { label: 'x' } })).status(),
  ).toBe(404);
  expect((await otherRequest.delete(`/api/companies/${mine.id}/accounts/${made.id}`)).status()).toBe(404);
  // Nor under their own company.
  expect((await reveal(otherRequest, theirs, made)).status()).toBe(404);
  // And I can't hang a number on theirs.
  expect(
    (await request.post(`/api/companies/${theirs.id}/accounts`, { data: { label: 'x', number: '1' } })).status(),
  ).toBe(404);

  // Untouched by all of that.
  expect(await (await reveal(request, mine, made)).json()).toEqual({ number });
});
