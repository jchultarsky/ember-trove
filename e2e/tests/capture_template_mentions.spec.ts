import { test, expect, type APIRequestContext } from './fixtures';

/**
 * Mentions of people in captures and templates (#426, slice 3). Both are
 * their owner's alone, so no row is kept: a token names the reader's own
 * person, read through aliases, and nobody else. Typing `@` in the editor
 * lists the author's own People.
 *
 * Every person here has `MARK` in the name, every capture and template
 * holds it; `wipe` removes them for both identities before and after.
 */

const MARK = 'ctmention';
const newStamp = () => `${MARK}${Date.now()}`;

type Person = { id: string; display_name: string };
type Name = { person_id: string; display_name: string; mine: boolean };

const token = (p: Person) => `@[${p.display_name}](person:${p.id})`;

async function wipe(...identities: APIRequestContext[]) {
  for (const who of identities) {
    const captures: { id: string; body: string }[] = await (await who.get('/api/captures')).json();
    for (const c of captures) if (c.body.includes(MARK)) await who.delete(`/api/captures/${c.id}`);
    const templates: { id: string; name: string }[] = await (await who.get('/api/templates')).json();
    for (const t of templates) if (t.name.includes(MARK)) await who.delete(`/api/templates/${t.id}`);
    const people: Person[] = await (
      await who.post('/api/people/search', { data: { q: MARK, limit: 100 } })
    ).json();
    for (const p of people) await who.delete(`/api/people/${p.id}`);
  }
}

test.beforeEach(async ({ request, otherRequest }) => wipe(request, otherRequest));
test.afterEach(async ({ request, otherRequest }) => wipe(request, otherRequest));

async function person(who: APIRequestContext, name: string): Promise<Person> {
  const made = await who.post('/api/people', { data: { display_name: name } });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

test('a capture picks a person with @ and its card names them', async ({ page, request }) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const made = await request.post('/api/captures', { data: { body: `Call ${stamp}` } });
  expect(made.status()).toBe(201);
  const { id } = (await made.json()) as { id: string };

  await page.goto('/tasks/captures');
  const card = page.locator(`[data-capture-id="${id}"]`);
  await card.getByRole('button', { name: 'Edit capture' }).click();
  const box = card.getByRole('textbox', { name: 'Capture text' });
  await expect(box).toBeFocused();
  await box.press('End');
  await box.pressSequentially(` @Ada ${stamp.slice(0, -3)}`);
  await expect(
    page.getByTestId('mention-picker').getByRole('option', { selected: true }),
  ).toContainText(ada.display_name);
  await box.press('Enter');
  await expect.poll(() => box.inputValue()).toContain(token(ada));
  await box.press('ControlOrMeta+Enter');

  const body = card.getByTestId('capture-body');
  await expect(body.locator('a.mention')).toHaveText(`@${ada.display_name}`);
  await expect(body.locator('a.mention')).toHaveAttribute('href', `/people/${ada.id}`);
  await expect(body).not.toContainText('person:');

  const listed = (await (await request.get('/api/captures')).json()) as {
    id: string;
    mentions?: Name[];
  }[];
  expect(listed.find((c) => c.id === id)?.mentions).toEqual([
    { person_id: ada.id, display_name: ada.display_name, mine: true },
  ]);
});

test("a capture naming someone else's person names nobody", async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = newStamp();
  const theirs = await person(otherRequest, `e2e Bo ${stamp}`);
  const made = await request.post('/api/captures', {
    data: { body: `Call ${token(theirs)} ${stamp}` },
  });
  expect(made.status()).toBe(201);
  const capture = (await made.json()) as { id: string; mentions?: Name[] };
  expect(capture.mentions ?? []).toEqual([]);

  await page.goto('/tasks/captures');
  const body = page.locator(`[data-capture-id="${capture.id}"]`).getByTestId('capture-body');
  await expect(body.locator('.mention-unresolved')).toHaveText(`@${theirs.display_name}`);
  await expect(body.locator('a.mention')).toHaveCount(0);
  await expect(body).not.toContainText('person:');
});

test("a template's preview names its owner's person, and @ picks one", async ({
  page,
  request,
}) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const made = await request.post('/api/templates', {
    data: {
      name: `e2e tpl ${stamp}`,
      description: null,
      node_type: 'article',
      body: `Ask ${token(ada)}`,
    },
  });
  expect(made.ok(), await made.text()).toBeTruthy();

  await page.goto('/templates');
  const card = page.getByTestId('template-card').filter({ hasText: `e2e tpl ${stamp}` });
  const preview = card.getByTestId('template-preview');
  await expect(preview.locator('a.mention')).toHaveText(`@${ada.display_name}`);
  await expect(preview).not.toContainText('person:');

  // The editor lists the author's own People.
  await card.locator('button[title="Edit"]').click();
  const box = page.locator('#template-body-markdown');
  await box.press('ControlOrMeta+End');
  await box.pressSequentially(` and @Ada ${stamp.slice(0, -3)}`);
  await expect(
    page.getByTestId('mention-picker').getByRole('option', { selected: true }),
  ).toContainText(ada.display_name);
  await box.press('Enter');
  await expect.poll(() => box.inputValue()).toContain(`Ask ${token(ada)} and ${token(ada)}`);
});
