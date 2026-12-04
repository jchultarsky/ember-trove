import { test, expect, type APIRequestContext } from './fixtures';

/**
 * People linked to Companies (S10b, #373; ONTOLOGY §8.1): a person's
 * Companies section, a company's People section, and the suggestions
 * made from the company lines typed on people.
 *
 * - The link replaces the text line.
 * - Nothing is made from a line without a press.
 * - Deleting a company gives its name back as text.
 * - Both ends are the caller's own.
 */

type Person = { id: string; display_name: string; company?: string | null; position?: string | null };
type Company = { id: string; name: string };
type Link = { company: Company; title?: string | null };

/** In every fixture's name and line, so a crashed attempt leaves nothing. */
const MARK = 'e2e lk';

async function wipe(who: APIRequestContext) {
  const people: Person[] = await (await who.post('/api/people/search', { data: { q: MARK, limit: 500 } })).json();
  for (const p of people) await who.delete(`/api/people/${p.id}`);
  const companies: Company[] = await (await who.get('/api/companies')).json();
  for (const c of companies.filter((c) => c.name.includes(MARK))) {
    await who.delete(`/api/companies/${c.id}`);
  }
  // A person whose line named a deleted company got it back: again.
  const again: Person[] = await (await who.post('/api/people/search', { data: { q: MARK, limit: 500 } })).json();
  for (const p of again) await who.delete(`/api/people/${p.id}`);
}

async function person(who: APIRequestContext, data: Record<string, unknown>): Promise<Person> {
  const made = await who.post('/api/people', { data });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

async function company(who: APIRequestContext, name: string): Promise<Company> {
  const made = await who.post('/api/companies', { data: { name } });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

async function link(who: APIRequestContext, p: Person, c: Company, title?: string) {
  const done = await who.put(`/api/people/${p.id}/companies/${c.id}`, { data: { title } });
  expect(done.status(), await done.text()).toBe(200);
}

const linksOf = async (who: APIRequestContext, p: Person): Promise<Link[]> =>
  (await who.get(`/api/people/${p.id}/companies`)).json();

const read = async (who: APIRequestContext, p: Person): Promise<Person> =>
  (await who.get(`/api/people/${p.id}`)).json();

test.beforeEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});
test.afterEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});

test('a line typed on people becomes a company and their links in one press', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const line = `${MARK} Engines ${stamp}`;
  const ada = await person(request, { display_name: `${MARK} Ada ${stamp}`, company: line, position: 'Founder' });
  const abe = await person(request, { display_name: `${MARK} Abe ${stamp}`, company: `  ${line.toUpperCase()} ` });

  await page.goto('/companies');
  const suggestion = page.getByTestId('line-suggestion').filter({ hasText: stamp });
  await expect(suggestion).toHaveCount(1);
  await expect(suggestion).toContainText('2 people');
  // Nothing was made by looking.
  const before: Company[] = await (await request.get('/api/companies')).json();
  expect(before.filter((c) => c.name.includes(stamp))).toHaveLength(0);

  await suggestion.getByRole('button', { name: /^Create the company/ }).click();
  await expect(page.getByText(`Linked 2 people to ${line}.`)).toBeVisible();
  await expect(page.getByTestId('line-suggestion').filter({ hasText: stamp })).toHaveCount(0);
  const row = page.getByTestId('company-row').filter({ hasText: stamp });
  await expect(row).toHaveCount(1);

  // The link replaced the line, and the position went onto the link.
  expect((await read(request, ada)).company ?? null).toBeNull();
  expect((await read(request, ada)).position ?? null).toBeNull();
  expect((await read(request, abe)).company ?? null).toBeNull();
  const adas = await linksOf(request, ada);
  expect(adas.map((l) => [l.company.name, l.title ?? null])).toEqual([[line, 'Founder']]);

  // The company's page lists them: the reverse view.
  await row.getByRole('link').click();
  const people = page.getByTestId('company-people');
  await expect(people.getByTestId('company-person-row')).toHaveCount(2);
  await expect(people.getByTestId('company-person-row').filter({ hasText: 'Ada' })).toContainText('Founder');

  // And from there, a person's page lists the company.
  await people.getByRole('link', { name: ada.display_name }).click();
  const section = page.getByTestId('person-companies');
  await expect(section.getByTestId('person-company-row')).toHaveCount(1);
  await expect(section.getByRole('link', { name: line })).toBeVisible();
  await expect(section.getByTestId('link-title')).toHaveText('Founder');
});

test('a line that names a company of yours is linked to it, and no second one is made', async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = `${Date.now()}`;
  const name = `${MARK} Initech ${stamp}`;
  const mine = await company(request, name);
  // Someone else's company of the same name is never offered.
  await company(otherRequest, name);
  const cy = await person(request, { display_name: `${MARK} Cy ${stamp}`, company: name.toLowerCase() });

  await page.goto('/companies');
  const suggestion = page.getByTestId('line-suggestion').filter({ hasText: stamp });
  await expect(suggestion.getByRole('button', { name: `Link to ${name}` })).toHaveCount(1);
  await suggestion.getByRole('button', { name: `Link to ${name}` }).click();
  await expect(page.getByText(`Linked 1 person to ${name}.`)).toBeVisible();

  const all: Company[] = await (await request.get('/api/companies')).json();
  expect(all.filter((c) => c.name.includes(stamp)).map((c) => c.id)).toEqual([mine.id]);
  expect((await linksOf(request, cy)).map((l) => l.company.id)).toEqual([mine.id]);
  expect((await read(request, cy)).company ?? null).toBeNull();
});

test("a person's page links a company, retitles the link and removes it", async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = `${Date.now()}`;
  const acme = await company(request, `${MARK} Acme ${stamp}`);
  const theirs = await company(otherRequest, `${MARK} Theirs ${stamp}`);
  const di = await person(request, { display_name: `${MARK} Di ${stamp}` });

  await page.goto(`/people/${di.id}`);
  const section = page.getByTestId('person-companies');
  await expect(section.getByTestId('no-person-companies')).toBeVisible();

  await section.getByRole('button', { name: 'Link a company' }).click();
  const form = section.getByTestId('link-company-form');
  const choice = form.getByRole('combobox', { name: 'Company' });
  // Only the caller's own companies are there to choose.
  await expect(choice.locator('option', { hasText: acme.name })).toHaveCount(1);
  await expect(choice.locator('option', { hasText: theirs.name })).toHaveCount(0);
  // Nothing chosen: said, and nothing sent.
  await form.getByRole('button', { name: 'Link' }).click();
  await expect(form.getByRole('alert')).toContainText('Choose a company');
  await choice.selectOption({ label: acme.name });
  await form.getByRole('textbox', { name: 'Title there' }).fill('Advisor');
  await form.getByRole('button', { name: 'Link' }).click();

  const row = section.getByTestId('person-company-row');
  await expect(row).toHaveCount(1);
  await expect(row.getByTestId('link-title')).toHaveText('Advisor');
  await expect(form).toHaveCount(0);

  // Retitle, from the keyboard.
  await row.getByRole('button', { name: `Edit the title at ${acme.name}` }).click();
  const field = row.getByRole('textbox', { name: `Title at ${acme.name}` });
  await field.fill('Board member');
  await field.press('Enter');
  await expect(section.getByTestId('link-title')).toHaveText('Board member');
  expect((await linksOf(request, di)).map((l) => l.title)).toEqual(['Board member']);

  // The people list says where they are.
  await page.goto('/people');
  await expect(page.getByTestId('person-row').filter({ hasText: di.display_name })).toContainText(
    `Board member, ${acme.name}`,
  );

  // Remove the link: the person stays, and so does the company.
  await page.goto(`/people/${di.id}`);
  await section.getByRole('button', { name: `Remove the link to ${acme.name}` }).click();
  await expect(section.getByTestId('no-person-companies')).toBeVisible();
  expect(await linksOf(request, di)).toHaveLength(0);
  expect((await request.get(`/api/companies/${acme.id}`)).status()).toBe(200);
});

test('linking a person to the company their line names takes the line off the card', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const acme = await company(request, `${MARK} Acme ${stamp}`);
  const ed = await person(request, {
    display_name: `${MARK} Ed ${stamp}`,
    company: acme.name,
    position: 'Engineer',
  });

  await page.goto(`/people/${ed.id}`);
  const card = page.getByTestId('person-card');
  await expect(card).toContainText('Engineer');
  const section = page.getByTestId('person-companies');
  await section.getByRole('button', { name: 'Link a company' }).click();
  const form = section.getByTestId('link-company-form');
  await form.getByRole('combobox', { name: 'Company' }).selectOption({ label: acme.name });
  await form.getByRole('button', { name: 'Link' }).click();

  // The title is their position, and the card no longer repeats either.
  await expect(section.getByTestId('link-title')).toHaveText('Engineer');
  await expect(card).not.toContainText('Engineer');
  await expect(card).not.toContainText(acme.name);
});

test('deleting a company says who is linked to it and gives them its name back', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const acme = await company(request, `${MARK} Acme ${stamp}`);
  const fay = await person(request, { display_name: `${MARK} Fay ${stamp}` });
  await link(request, fay, acme, 'CTO');

  await page.goto(`/companies/${acme.id}`);
  await page.getByTestId('company-card').getByRole('button', { name: 'Delete company' }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Confirm delete' });
  await expect(confirm.getByTestId('delete-details')).toContainText('its link to 1 person');
  await expect(confirm.getByTestId('delete-warning')).toContainText('company line');
  await confirm.getByRole('button', { name: 'Delete' }).click();
  await expect(page).toHaveURL(/\/companies$/);

  const after = await read(request, fay);
  expect(after.company).toBe(acme.name);
  expect(after.position).toBe('CTO');
  expect(await linksOf(request, fay)).toHaveLength(0);
});

test("someone else's person and company are not there to link", async ({ request, otherRequest }) => {
  const stamp = `${Date.now()}`;
  const mine = await company(request, `${MARK} Mine ${stamp}`);
  const theirs = await company(otherRequest, `${MARK} Theirs ${stamp}`);
  const me = await person(request, { display_name: `${MARK} Me ${stamp}` });
  const them = await person(otherRequest, { display_name: `${MARK} Them ${stamp}` });
  const missing = '00000000-0000-4000-8000-000000000000';

  const put = (p: string, c: string) => request.put(`/api/people/${p}/companies/${c}`, { data: {} });
  for (const [foreign, gone] of [
    [await put(me.id, theirs.id), await put(me.id, missing)],
    [await put(them.id, mine.id), await put(missing, mine.id)],
  ]) {
    expect(foreign.status()).toBe(404);
    expect(await foreign.json()).toEqual(await gone.json());
  }
  expect(await linksOf(request, me)).toHaveLength(0);
  // Their suggestions and links are their own.
  expect((await request.get(`/api/people/${them.id}/companies`)).status()).toBe(404);
});
