import { test, expect, type APIRequestContext, type Page } from './fixtures';

/**
 * Companies (S10a, #368; ONTOLOGY §8): the registry, a company's page and
 * the one editor. A company is its owner's alone, a shared domain is a
 * warning and never a refusal, and a save carries the version it was
 * made from.
 */

type Company = { id: string; name: string; updated_at: string; website?: string | null };

/** In every fixture's name, so a crashed attempt leaves nothing behind. */
const MARK = 'e2e co';

async function wipeCompanies(request: APIRequestContext) {
  const all: Company[] = await (await request.get('/api/companies')).json();
  for (const c of all.filter((c) => c.name.includes(MARK))) {
    await request.delete(`/api/companies/${c.id}`);
  }
}

async function makeCompany(request: APIRequestContext, data: Record<string, unknown>): Promise<Company> {
  const made = await request.post('/api/companies', { data });
  expect(made.status()).toBe(201);
  return made.json();
}

/** The shared company editor: a dialog (desktop) or sheet (phone). */
const editor = (page: Page) => page.getByRole('dialog', { name: /New company|Edit company/ });

test.beforeEach(async ({ request, otherRequest }) => {
  await wipeCompanies(request);
  await wipeCompanies(otherRequest);
});
test.afterEach(async ({ request, otherRequest }) => {
  await wipeCompanies(request);
  await wipeCompanies(otherRequest);
});

test('the registry: add a company, find it, read its page and edit it', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const name = `${MARK} Acme ${stamp}`;
  await makeCompany(request, { name: `${MARK} Zenith ${stamp}`, industry: 'Optics' });

  await page.goto('/companies');
  await page.getByRole('button', { name: 'New company' }).click();
  const dlg = editor(page);
  await expect(dlg.getByRole('textbox', { name: 'Name', exact: true })).toBeFocused();
  await dlg.getByRole('textbox', { name: 'Name', exact: true }).fill(name);
  await dlg.getByRole('textbox', { name: 'Industry' }).fill('Logistics');
  await dlg.getByRole('button', { name: 'Add another name' }).click();
  await dlg.getByRole('textbox', { name: 'Another name' }).fill(`Roadrunner${stamp}`);
  // Typed without a scheme: the editor sends it as https.
  await dlg.getByRole('textbox', { name: 'Website' }).fill(`acme-${stamp}.example/about`);
  await dlg.getByRole('button', { name: 'Add email' }).click();
  await dlg.getByRole('textbox', { name: 'email', exact: true }).fill(`support.${stamp}@example.com`);
  await dlg.getByRole('button', { name: 'Add key link' }).click();
  await dlg.getByRole('textbox', { name: 'Key link label' }).fill('Payroll');
  await dlg.getByRole('textbox', { name: 'Key link address' }).fill(`pay.acme-${stamp}.example/login`);
  await dlg.getByRole('textbox', { name: 'Notes' }).fill('They ship **anvils**.');
  await dlg.getByRole('button', { name: 'Save' }).click();
  await expect(dlg).toHaveCount(0);

  // It stays on the registry, with the new row marked.
  const row = page.getByTestId('company-row').filter({ hasText: name });
  await expect(row).toHaveAttribute('data-new', 'true');
  await expect(row).toContainText(`Logistics · acme-${stamp}.example`);

  // The filter finds it by another name, and says when nothing matches.
  const filter = page.getByRole('searchbox', { name: 'Filter companies' });
  await filter.fill(`roadrunner${stamp}`);
  await expect(page.getByTestId('company-row')).toHaveCount(1);
  await expect(row).toBeVisible();
  await filter.fill(`nothing-is-called-${stamp}`);
  await expect(page.getByTestId('no-company-matches')).toBeVisible();
  // The filter never leaves the page.
  expect(new URL(page.url()).search).toBe('');
  await filter.fill('');

  // The row is a link: it opens from the keyboard.
  const link = row.getByRole('link');
  await link.focus();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/\/companies\/[0-9a-f-]{36}$/);
  const card = page.getByTestId('company-card');
  await expect(card.getByRole('heading', { name })).toBeVisible();
  await expect(card.getByTestId('company-alternate-names')).toContainText(`Roadrunner${stamp}`);
  const site = card.getByTestId('company-website').getByRole('link');
  await expect(site).toHaveAttribute('href', `https://acme-${stamp}.example/about`);
  await expect(site).toHaveAttribute('rel', 'noopener noreferrer');
  await expect(card.getByTestId('company-key-links').getByRole('link', { name: 'Payroll' })).toHaveAttribute(
    'href',
    `https://pay.acme-${stamp}.example/login`,
  );
  await expect(card.getByRole('link', { name: `support.${stamp}@example.com` })).toBeVisible();
  // The notes are Markdown.
  await expect(card.getByTestId('company-body').locator('strong')).toHaveText('anvils');

  // Edit: the same editor, opened with everything the company holds.
  await card.getByRole('button', { name: 'Edit company' }).click();
  await expect(editor(page).getByRole('textbox', { name: 'Name', exact: true })).toHaveValue(name);
  await expect(editor(page).getByRole('textbox', { name: 'email', exact: true })).toHaveValue(
    `support.${stamp}@example.com`,
  );
  await expect(editor(page).getByRole('textbox', { name: 'Another name' })).toHaveValue(`Roadrunner${stamp}`);
  await expect(editor(page).getByRole('textbox', { name: 'Key link label' })).toHaveValue('Payroll');
  await editor(page).getByRole('textbox', { name: 'Description' }).fill('Anvils, delivered.');
  await editor(page).getByRole('button', { name: 'Remove key link' }).click();
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page)).toHaveCount(0);
  await expect(card).toContainText('Anvils, delivered.');
  await expect(card.getByTestId('company-key-links')).toHaveCount(0);

  // A refusal is said in the form, in words, and nothing is saved.
  await card.getByRole('button', { name: 'Edit company' }).click();
  await editor(page).getByRole('textbox', { name: 'Time zone' }).fill('not a zone!');
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page).getByRole('alert')).toContainText('time zone');
  await editor(page).getByRole('button', { name: 'Cancel' }).click();
  await expect(card.getByTestId('company-time-zone')).toHaveCount(0);
});

test('a shared domain is said and never refuses a save', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const host = `shared-${stamp}.example`;
  const first = await makeCompany(request, { name: `${MARK} Parent ${stamp}`, website: `https://www.${host}/` });
  const second = `${MARK} Subsidiary ${stamp}`;

  await page.goto('/companies');
  await page.getByRole('button', { name: 'New company' }).click();
  const dlg = editor(page);
  await dlg.getByRole('textbox', { name: 'Name', exact: true }).fill(second);
  const warning = dlg.getByTestId('same-domain-warning');
  await expect(warning).toBeEmpty();
  // Another spelling of the same host, with no scheme.
  await dlg.getByRole('textbox', { name: 'Website' }).fill(`${host.toUpperCase()}:443/de`);
  await expect(warning).toContainText('Already at this domain');
  await expect(warning.getByRole('link', { name: first.name })).toHaveAttribute('href', `/companies/${first.id}`);
  // A different host: the warning goes.
  await dlg.getByRole('textbox', { name: 'Website' }).fill(`other-${stamp}.example`);
  await expect(warning).toBeEmpty();
  await dlg.getByRole('textbox', { name: 'Website' }).fill(host);
  await expect(warning).toContainText('You can still save');
  await dlg.getByRole('button', { name: 'Save' }).click();
  await expect(dlg).toHaveCount(0);

  // Each one's page names the other.
  await page.getByTestId('company-row').filter({ hasText: second }).getByRole('link').click();
  await expect(page.getByTestId('same-domain').getByRole('link', { name: first.name })).toBeVisible();
  await page.getByTestId('same-domain').getByRole('link', { name: first.name }).click();
  await expect(page).toHaveURL(new RegExp(`/companies/${first.id}$`));
  await expect(page.getByTestId('same-domain').getByRole('link', { name: second })).toBeVisible();
});

test('a company is its owner’s alone', async ({ page, request, otherRequest }) => {
  const stamp = `${Date.now()}`;
  const host = `private-${stamp}.example`;
  const theirs = await makeCompany(otherRequest, {
    name: `${MARK} Theirs ${stamp}`,
    website: `https://${host}`,
    body: 'Private.',
  });
  const mine = await makeCompany(request, { name: `${MARK} Mine ${stamp}`, website: `https://${host}` });

  // Another account's company reads exactly like one that doesn't exist.
  const missing = '00000000-0000-4000-8000-000000000000';
  const foreign = await request.get(`/api/companies/${theirs.id}`);
  const absent = await request.get(`/api/companies/${missing}`);
  expect(foreign.status()).toBe(404);
  expect(await foreign.text()).toBe(await absent.text());
  expect(
    (
      await request.put(`/api/companies/${theirs.id}`, {
        data: { name: 'taken', expected_updated_at: theirs.updated_at },
      })
    ).status(),
  ).toBe(404);
  expect((await request.delete(`/api/companies/${theirs.id}`)).status()).toBe(404);
  const list: Company[] = await (await request.get('/api/companies')).json();
  expect(list.map((c) => c.id)).not.toContain(theirs.id);

  // The same domain in another account is nobody's business here.
  const viewed = await (await request.get(`/api/companies/${mine.id}`)).json();
  expect(viewed.same_domain).toEqual([]);
  const asked = await request.post('/api/companies/same-domain', { data: { website: `https://${host}` } });
  expect((await asked.json()).map((c: Company) => c.id)).toEqual([mine.id]);

  // And the page says so, without a card.
  await page.goto(`/companies/${theirs.id}`);
  await expect(page.getByTestId('company-missing')).toBeVisible();
  await expect(page.getByTestId('company-card')).toHaveCount(0);
  await page.goto('/companies');
  await expect(page.getByTestId('company-row').filter({ hasText: mine.name })).toBeVisible();
  await expect(page.getByTestId('company-row').filter({ hasText: theirs.name })).toHaveCount(0);
  // Theirs is untouched.
  expect((await otherRequest.get(`/api/companies/${theirs.id}`)).status()).toBe(200);
});

test('a save from a page that is out of date writes nothing', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const c = await makeCompany(request, { name: `${MARK} Stale ${stamp}`, industry: 'Before' });

  await page.goto(`/companies/${c.id}`);
  await page.getByTestId('company-card').getByRole('button', { name: 'Edit company' }).click();
  await editor(page).getByRole('textbox', { name: 'Description' }).fill('Typed here.');
  // Changed somewhere else meanwhile.
  const elsewhere = await request.put(`/api/companies/${c.id}`, {
    data: { name: c.name, industry: 'Elsewhere', expected_updated_at: c.updated_at },
  });
  expect(elsewhere.status()).toBe(200);
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page).getByRole('alert')).toContainText('changed somewhere else');
  const stored = (await (await request.get(`/api/companies/${c.id}`)).json()).company;
  expect(stored.industry).toBe('Elsewhere');
  expect(stored.description ?? null).toBeNull();

  // A reload offers what was typed, on the company as it is now.
  await page.reload();
  await expect(editor(page).getByTestId('form-draft-recovery')).toContainText('changed since');
  await expect(editor(page).getByRole('textbox', { name: 'Description' })).toHaveValue('Typed here.');
  await expect(editor(page).getByRole('textbox', { name: 'Industry' })).toHaveValue('Elsewhere');
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page)).toHaveCount(0);
  const after = (await (await request.get(`/api/companies/${c.id}`)).json()).company;
  expect(after.industry).toBe('Elsewhere');
  expect(after.description).toBe('Typed here.');

  // The API itself: no version is a 422, an old one a 412.
  expect((await request.put(`/api/companies/${c.id}`, { data: { name: c.name } })).status()).toBe(422);
  expect(
    (
      await request.put(`/api/companies/${c.id}`, {
        data: { name: c.name, expected_updated_at: c.updated_at },
      })
    ).status(),
  ).toBe(412);
});

test('an edit opened before the page has read a save again starts from what was saved', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const c = await makeCompany(request, { name: `${MARK} Twice ${stamp}`, industry: 'Before' });
  const card = page.getByTestId('company-card');

  await page.goto(`/companies/${c.id}`);
  await card.getByRole('button', { name: 'Edit company' }).click();
  await editor(page).getByRole('textbox', { name: 'Industry' }).fill('First save');

  // The page's read of the company after the save is held.
  const held: (() => Promise<void>)[] = [];
  const read = (url: URL) => url.pathname === `/api/companies/${c.id}`;
  await page.route(read, (route) => {
    if (route.request().method() !== 'GET') return route.fallback();
    held.push(() => route.continue());
  });
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page)).toHaveCount(0);
  await expect.poll(() => held.length).toBeGreaterThan(0);

  // Edit again while it is on its way: the form holds what was saved, and
  // its save is made from that version, so it goes through.
  await card.getByRole('button', { name: 'Edit company' }).click();
  await expect(editor(page).getByRole('textbox', { name: 'Industry' })).toHaveValue('First save');
  await editor(page).getByRole('textbox', { name: 'Description' }).fill('Second save');
  await editor(page).getByRole('button', { name: 'Save' }).click();
  await expect(editor(page)).toHaveCount(0);
  for (const go of held) await go();
  await page.unroute(read);
  const stored = (await (await request.get(`/api/companies/${c.id}`)).json()).company;
  expect(stored.industry).toBe('First save');
  expect(stored.description).toBe('Second save');
});

test('what is typed for a new company survives a reload, and Escape can be undone', async ({ page }) => {
  const stamp = `${Date.now()}`;
  const name = `${MARK} Draft ${stamp}`;
  await page.goto('/companies');
  await page.getByRole('button', { name: 'New company' }).click();
  await editor(page).getByRole('textbox', { name: 'Name', exact: true }).fill(name);
  await editor(page).getByRole('textbox', { name: 'Industry' }).fill('Typed');
  await page.reload();
  await expect(editor(page).getByTestId('form-draft-recovery')).toBeVisible();
  await expect(editor(page).getByRole('textbox', { name: 'Name', exact: true })).toHaveValue(name);
  await expect(editor(page).getByRole('textbox', { name: 'Industry' })).toHaveValue('Typed');

  // Escape discards, and Undo brings the form back as it was.
  await editor(page).getByRole('textbox', { name: 'Name', exact: true }).press('Escape');
  await expect(editor(page)).toHaveCount(0);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(editor(page).getByRole('textbox', { name: 'Name', exact: true })).toHaveValue(name);

  // Cancel ends it: the next load opens nothing, and nothing was saved.
  await editor(page).getByRole('button', { name: 'Cancel' }).click();
  await expect(editor(page)).toHaveCount(0);
  await page.reload();
  await expect(page.locator('main')).toBeVisible();
  await expect(page.getByRole('button', { name: 'New company' })).toBeVisible();
  await expect(editor(page)).toHaveCount(0);
  await expect(page.getByTestId('company-row').filter({ hasText: name })).toHaveCount(0);
});

test('deleting a company asks first', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const c = await makeCompany(request, { name: `${MARK} Gone ${stamp}` });
  await page.goto(`/companies/${c.id}`);
  await page.getByTestId('company-card').getByRole('button', { name: 'Delete company' }).click();
  const confirm = page.getByRole('alertdialog', { name: 'Confirm delete' });
  await expect(confirm).toContainText(c.name);
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  expect((await request.get(`/api/companies/${c.id}`)).status()).toBe(200);

  await page.getByTestId('company-card').getByRole('button', { name: 'Delete company' }).click();
  await confirm.getByRole('button', { name: 'Delete' }).click();
  await expect(page).toHaveURL(/\/companies$/);
  await expect(page.getByTestId('company-row').filter({ hasText: c.name })).toHaveCount(0);
  expect((await request.get(`/api/companies/${c.id}`)).status()).toBe(404);
});

test('a company’s text cannot run anything, and only web addresses become links', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  // The API refuses an address that is not a web address.
  for (const bad of ['javascript:alert(1)', 'data:text/html,x', 'https://', 'https://a b.example']) {
    const refused = await request.post('/api/companies', { data: { name: `${MARK} Bad ${stamp}`, website: bad } });
    expect(refused.status(), bad).toBe(422);
    const link = await request.post('/api/companies', {
      data: { name: `${MARK} Bad ${stamp}`, key_links: [{ label: 'x', url: bad }] },
    });
    expect(link.status(), bad).toBe(422);
  }
  const c = await makeCompany(request, {
    name: `${MARK} <b>Hostile</b> ${stamp}`,
    description: '<img src=x onerror="window.__pwned = 1">',
    body: 'Before.\n\n<script>window.__pwned = 1</script>\n\n<img src=x onerror="window.__pwned = 1">\n\n[a link](javascript:window.__pwned=1)\n\nAfter.',
  });
  await page.goto(`/companies/${c.id}`);
  const card = page.getByTestId('company-card');
  // The name and the description are text.
  await expect(card.getByRole('heading', { level: 1 })).toContainText('<b>Hostile</b>');
  await expect(card).toContainText('<img src=x onerror=');
  const body = card.getByTestId('company-body');
  await expect(body).toContainText('After.');
  await expect(body.locator('script')).toHaveCount(0);
  const attrs = await body.evaluate((el) =>
    [...el.querySelectorAll('*')].flatMap((n) => [...n.attributes].map((a) => `${a.name}=${a.value}`)),
  );
  expect(attrs.filter((a) => /^on|javascript:/i.test(a))).toEqual([]);
  expect(await page.evaluate(() => (window as unknown as { __pwned?: number }).__pwned)).toBeUndefined();
});
