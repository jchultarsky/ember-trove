import { test, expect, type APIRequestContext, type Page } from './fixtures';

/**
 * The person editor's draft and version (#170, S8c), where a form and the
 * page it sits on can disagree:
 *
 * - a save carries the version its values were read at, not the newest one
 *   the page holds when Save is pressed;
 * - an Undo acts only while the dialog it would reopen is closed;
 * - a save that lands after its page was left still drops the draft.
 */

const MARK = 'pedit';
const newStamp = () => `${MARK}${Date.now()}`;

type Person = {
  id: string;
  display_name: string;
  company?: string | null;
  position?: string | null;
  updated_at: string;
};

async function wipe(who: APIRequestContext) {
  const people: Person[] = await (await who.post('/api/people/search', { data: { q: MARK, limit: 100 } })).json();
  for (const p of people) await who.delete(`/api/people/${p.id}`);
}

async function person(who: APIRequestContext, data: Record<string, unknown>): Promise<Person> {
  const made = await who.post('/api/people', { data });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

const editor = (page: Page) => page.getByRole('dialog', { name: /New person|Edit person/ });
const merge = (page: Page) => page.getByRole('alertdialog', { name: 'Merge two people' });
const card = (page: Page) => page.getByTestId('person-card');

/** The person drafts this device holds. */
const drafts = (page: Page) =>
  page.evaluate(() => Object.keys(localStorage).filter((k) => k.includes(':person:')).length);

test.beforeEach(async ({ request }) => {
  await wipe(request);
});

test.afterEach(async ({ request }) => {
  await wipe(request);
});

test('a form put back before the page has read the person again does not save over a merge', async ({
  page,
  request,
}) => {
  const stamp = newStamp();
  const ada = await person(request, { display_name: `e2e Ada ${stamp}` });
  const abe = await person(request, { display_name: `e2e Abe ${stamp}`, company: `Initech ${stamp}` });

  await page.goto(`/people/${ada.id}`);
  await card(page).getByRole('button', { name: 'Edit person' }).click();
  await editor(page).getByRole('textbox', { name: 'Position' }).fill('Typed before');
  await page.keyboard.press('Escape');
  await expect(editor(page)).toHaveCount(0);
  const undo = page.getByRole('button', { name: 'Undo' });
  await expect(undo).toBeVisible();

  // Someone is merged into her from the card. The page's read of her
  // after the merge is held: Undo is pressed while it is on its way.
  await card(page).getByRole('button', { name: 'Merge with another person' }).click();
  await merge(page).getByRole('searchbox').fill(abe.display_name);
  await merge(page).getByTestId('merge-candidate').click();
  // The plan reads her too: it is on screen before anything is held.
  await expect(merge(page).getByTestId('merge-confirm')).toBeVisible();
  let release: () => void = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  const reads = (url: URL) => url.pathname === `/api/people/${ada.id}`;
  await page.route(reads, async (route) => {
    if (route.request().method() !== 'GET') return route.fallback();
    await held;
    await route.continue();
  });
  await merge(page).getByTestId('merge-confirm').click();
  await expect(merge(page)).toHaveCount(0);
  await undo.click();
  // The form is as it was read before the merge: the page knows no better.
  await expect(editor(page).getByRole('textbox', { name: 'Position' })).toHaveValue('Typed before');
  await expect(editor(page).getByRole('textbox', { name: 'Company' })).toHaveValue('');

  // Now the read lands, and the page holds the version after the merge.
  release();
  await expect(card(page)).toContainText(`Initech ${stamp}`);
  await page.unroute(reads);

  // The form's values are older than that version: the save is refused.
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page).getByRole('alert')).toContainText('Not saved. This person was changed somewhere else');
  const after: Person = await (await request.get(`/api/people/${ada.id}`)).json();
  expect(after.company).toBe(`Initech ${stamp}`);
  expect(after.position ?? null).toBeNull();
});

test('an Undo pressed over a dialog that was opened again changes nothing in it', async ({ page, request }) => {
  const stamp = newStamp();
  const mary = await person(request, { display_name: `e2e Mary ${stamp}` });

  await page.goto(`/people/${mary.id}`);
  await card(page).getByRole('button', { name: 'Edit person' }).click();
  await editor(page).getByRole('textbox', { name: 'Company' }).fill('Somerville');
  await page.keyboard.press('Escape');
  await expect(editor(page)).toHaveCount(0);
  const undo = page.getByRole('button', { name: 'Undo' });
  await expect(undo).toBeVisible();

  // The dialog is opened again and typed in while the toast is still up.
  await card(page).getByRole('button', { name: 'Edit person' }).click();
  await editor(page).getByRole('textbox', { name: 'Position' }).fill('Fresh');
  // The toast may sit under the dialog's backdrop: the press is sent to it.
  await undo.dispatchEvent('click');

  // The form in use is left as it is.
  await expect(editor(page).getByRole('textbox', { name: 'Position' })).toHaveValue('Fresh');
  await expect(editor(page).getByRole('textbox', { name: 'Company' })).toHaveValue('');
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page)).toHaveCount(0);
  const saved: Person = await (await request.get(`/api/people/${mary.id}`)).json();
  expect(saved.position).toBe('Fresh');
  expect(saved.company ?? null).toBeNull();
});

test('a save that lands after its page was left keeps no draft', async ({ page, request }) => {
  const stamp = newStamp();
  const name = `e2e Grace ${stamp}`;

  // In-app navigation first, so Back leaves the People page without a load.
  await page.goto('/tags');
  await expect(page.locator('main')).toBeVisible();
  await page.getByRole('button', { name: /People$/ }).click();
  await page.getByRole('button', { name: 'New person' }).click();
  await editor(page).getByRole('textbox', { name: 'Name' }).fill(name);

  // The save reaches the server; its answer is withheld.
  let answer: () => void = () => {};
  const withheld = new Promise<void>((resolve) => {
    answer = resolve;
  });
  let committed: () => void = () => {};
  const landed = new Promise<void>((resolve) => {
    committed = resolve;
  });
  const saves = (url: URL) => url.pathname === '/api/people';
  await page.route(saves, async (route) => {
    if (route.request().method() !== 'POST') return route.fallback();
    const response = await route.fetch();
    committed();
    await withheld;
    await route.fulfill({ response });
  });
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await landed;

  // The page is left while the answer is on its way: the unmount keeps
  // what the dialog held, as it does for any open dialog.
  await page.goBack();
  await expect(editor(page)).toHaveCount(0);
  await expect.poll(() => drafts(page)).toBe(1);

  // The answer arrives: she is saved, so nothing is left to offer.
  answer();
  await expect.poll(() => drafts(page)).toBe(0);
  await page.unroute(saves);
  await page.getByRole('button', { name: /People$/ }).click();
  await expect(page.getByRole('button', { name: 'New person' })).toBeVisible();
  await expect(page.getByText(name)).toBeVisible();
  await expect(editor(page)).toHaveCount(0);
  const found: Person[] = await (await request.post('/api/people/search', { data: { q: String(stamp), limit: 100 } })).json();
  expect(found).toHaveLength(1);
});

test('a refused save with nothing typed does not promise a kept draft', async ({ page, request }) => {
  const stamp = newStamp();
  const ada = await person(request, { display_name: `e2e Ada ${stamp}` });

  await page.goto(`/people/${ada.id}`);
  await card(page).getByRole('button', { name: 'Edit person' }).click();
  await expect(editor(page)).toBeVisible();

  // She is changed elsewhere; this tab typed nothing and presses Save.
  const elsewhere = await request.put(`/api/people/${ada.id}`, {
    data: { display_name: ada.display_name, position: `Elsewhere ${stamp}`, emails: [] },
  });
  expect(elsewhere.status()).toBe(200);
  await editor(page).getByRole('button', { name: 'Save' }).click();
  const refused = editor(page).getByRole('alert');
  await expect(refused).toContainText('Not saved. This person was changed somewhere else');
  await expect(refused).toContainText('Reload the page');
  // There is nothing to offer after the reload, so nothing is promised.
  await expect(refused).not.toContainText('kept on this device');
  expect(await drafts(page)).toBe(0);
});
