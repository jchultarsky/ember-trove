import { test, expect, createProject, shareNode, type APIRequestContext, type Page } from './fixtures';

/**
 * Birthdays (S11b, #383; ONTOLOGY §11): a month and a day on a Person, and
 * the year when it is known. Computed onto the days they fall on, never
 * stored as events; the owner's alone.
 */

const MARK = 'e2e bd';
const OTHER_SUBJECT = 'e2e-other-user';

type Person = { id: string; display_name: string; birthday: { month: number; day: number; year: number | null } | null };

/** Every person of this spec, for one identity: a retry starts clean. */
async function wipe(request: APIRequestContext) {
  const people: Person[] = await (await request.post('/api/people/search', { data: { q: MARK, limit: 500 } })).json();
  for (const p of people) await request.delete(`/api/people/${p.id}`);
}

const editor = (page: Page) => page.getByRole('dialog', { name: /New person|Edit person/ });

test.beforeEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});

test.afterEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});

test('a person: a birthday is a month and a day, the year optional, and half of one is refused', async ({
  page,
  request,
}) => {
  const name = `${MARK} Ada ${Date.now()}`;
  await page.goto('/people');
  await page.getByRole('button', { name: 'New person' }).click();
  const dlg = editor(page);
  await dlg.getByRole('textbox', { name: 'Name' }).fill(name);
  const field = dlg.getByTestId('birthday-field');
  const month = field.getByRole('combobox', { name: 'Birthday month' });
  const day = field.getByRole('textbox', { name: 'Birthday day' });
  const year = field.getByRole('textbox', { name: /Birthday year/ });

  // A day with no month is said, and nothing is saved.
  await day.fill('10');
  await dlg.getByRole('button', { name: 'Save' }).click();
  await expect(dlg.getByRole('alert')).toContainText('A birthday needs a month and a day.');
  await expect(dlg).toBeVisible();

  // A day that month doesn't have.
  await month.selectOption({ label: 'February' });
  await day.fill('30');
  await dlg.getByRole('button', { name: 'Save' }).click();
  await expect(dlg.getByRole('alert')).toContainText('not a day of that month');

  // Without a year.
  await month.selectOption({ label: 'December' });
  await day.fill('10');
  await dlg.getByRole('button', { name: 'Save' }).click();
  await expect(dlg).toBeHidden();
  const [made]: Person[] = await (await request.post('/api/people/search', { data: { q: name, limit: 100 } })).json();
  expect(made.birthday).toEqual({ month: 12, day: 10, year: null });

  // The card says it, and the editor opens on it.
  await page.goto(`/people/${made.id}`);
  const card = page.getByTestId('person-card');
  await expect(card.getByTestId('person-birthday')).toContainText('10 December');
  await card.getByRole('button', { name: 'Edit person' }).click();
  await expect(month).toHaveValue('12');
  await expect(day).toHaveValue('10');
  await expect(year).toHaveValue('');

  // With the year.
  await year.fill('1815');
  await dlg.getByRole('button', { name: 'Save' }).click();
  await expect(dlg).toBeHidden();
  await expect(card.getByTestId('person-birthday')).toContainText('10 December 1815');

  // Cleared: all three boxes blank.
  await card.getByRole('button', { name: 'Edit person' }).click();
  await month.selectOption({ label: 'Month' });
  await day.fill('');
  await year.fill('');
  await dlg.getByRole('button', { name: 'Save' }).click();
  await expect(dlg).toBeHidden();
  await expect(card.getByTestId('person-birthday')).toHaveCount(0);
  const cleared: Person = await (await request.get(`/api/people/${made.id}`)).json();
  expect(cleared.birthday).toBeNull();
});

test('the days a birthday falls on: its own each year, the 28th for a leapling, an age with a year', async ({
  request,
}) => {
  const stamp = Date.now();
  const make = async (name: string, birthday: object) => {
    const resp = await request.post('/api/people', { data: { display_name: `${MARK} ${name} ${stamp}`, birthday } });
    expect(resp.status()).toBe(201);
    return (await resp.json()) as Person;
  };
  const ada = await make('Ada', { month: 12, day: 10, year: 1986 });
  const leap = await make('Leap', { month: 2, day: 29 });

  const read = async (from: string, to: string) => {
    const resp = await request.get(`/api/people/birthdays?from=${from}&to=${to}`);
    expect(resp.status()).toBe(200);
    const all: { person_id: string; on_day: string; age: number | null }[] = await resp.json();
    return all.filter((b) => [ada.id, leap.id].includes(b.person_id));
  };
  expect(await read('2026-12-01', '2026-12-31')).toEqual([
    { person_id: ada.id, display_name: ada.display_name, on_day: '2026-12-10', age: 40 },
  ]);
  // No 29 February in 2027: shown on the 28th. In 2028, on the 29th.
  expect((await read('2027-02-01', '2027-03-31')).map((b) => b.on_day)).toEqual(['2027-02-28']);
  expect((await read('2028-02-01', '2028-03-31')).map((b) => b.on_day)).toEqual(['2028-02-29']);
  // A window the wrong way round, or far too long, reads nothing.
  expect((await request.get('/api/people/birthdays?from=2027-01-01&to=2026-01-01')).status()).toBe(422);
  expect((await request.get('/api/people/birthdays?from=2000-01-01&to=2026-01-01')).status()).toBe(422);
  // A birthday that is no day is refused, and the refusal names no value.
  const bad = await request.post('/api/people', {
    data: { display_name: `${MARK} Bad ${stamp}`, birthday: { month: 2, day: 29, year: 1997 } },
  });
  expect(bad.status()).toBe(422);
  expect(await bad.text()).not.toContain('1997');
});

test('privacy: a birthday is its owner’s alone, on a shared project too', async ({ request, otherRequest }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK} project ${stamp}`);
  try {
    const ada: Person = await (
      await request.post('/api/people', {
        data: { display_name: `${MARK} Ada ${stamp}`, birthday: { month: 12, day: 10, year: 1815 } },
      })
    ).json();
    const added = await request.post(`/api/nodes/${project.id}/people`, { data: { person_id: ada.id, role: 'Sponsor' } });
    expect(added.status()).toBe(201);
    await shareNode(request, project.id, OTHER_SUBJECT, 'editor');

    // The owner's membership carries the card, birthday included.
    const mine = await (await request.get(`/api/nodes/${project.id}/people`)).text();
    expect(mine).toContain('"birthday":{"month":12,"day":10,"year":1815}');

    // The sharee is told the name and the role: no birthday, not even the key.
    // The whole answer is compared, so any further field fails. (Searching
    // its text for the year misfired whenever the stamp in the name held
    // "1815": 2026-12-19.)
    const theirs = await (await otherRequest.get(`/api/nodes/${project.id}/people`)).json();
    expect(theirs).toEqual([
      { id: expect.any(String), person_id: ada.id, display_name: ada.display_name, role: 'Sponsor' },
    ]);

    // Their own birthdays hold nobody of the owner's, and the person is a 404.
    const window = '/api/people/birthdays?from=2026-12-01&to=2026-12-31';
    expect(await (await otherRequest.get(window)).text()).not.toContain(ada.id);
    expect(await (await request.get(window)).text()).toContain(ada.id);
    expect((await otherRequest.get(`/api/people/${ada.id}`)).status()).toBe(404);

    // A save that leaves the key out (a tab from before birthdays) keeps it.
    const older = await request.put(`/api/people/${ada.id}`, { data: { display_name: ada.display_name, addresses: [] } });
    expect(older.status()).toBe(200);
    expect(((await older.json()) as Person).birthday).toEqual({ month: 12, day: 10, year: 1815 });
  } finally {
    await request.delete(`/api/nodes/${project.id}`);
  }
});
