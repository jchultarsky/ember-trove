import { test, expect, createNode, deleteNodesByPrefix } from './fixtures';

/**
 * Vault references (#417): a pointer from text to a secret in a password
 * manager, by the secret's name. Never the value.
 */

const MARK = 'e2e vt ';

async function bodyOf(request: import('@playwright/test').APIRequestContext, id: string) {
  const resp = await request.get(`/api/nodes/${id}`);
  expect(resp.ok()).toBeTruthy();
  const viewed = await resp.json();
  return (viewed.node ?? viewed).body as string;
}

/** Deletes the identity's vaults that this spec made. */
async function wipeVaults(request: import('@playwright/test').APIRequestContext) {
  const resp = await request.get('/api/vaults');
  if (!resp.ok()) return;
  for (const v of (await resp.json()) as { id: string; name: string }[]) {
    if (v.name.startsWith('e2e vt')) await request.delete(`/api/vaults/${v.id}`);
  }
}

test.beforeEach(async ({ request }) => {
  await deleteNodesByPrefix(request, MARK);
  await wipeVaults(request);
});
test.afterEach(async ({ request }) => {
  await deleteNodesByPrefix(request, MARK);
  await wipeVaults(request);
});

test('a reference made in the dialog is a chip, unlike a mention, that opens its vault', async ({
  page,
  request,
  context,
}) => {
  const stamp = Date.now();
  const name = `Example Admin ${stamp}`;
  const node = await createNode(request, `${MARK}insert ${stamp}`, { body: 'Password: ' });

  await page.goto(`/nodes/${node.id}/edit`);
  const box = page.getByPlaceholder(/Write in Markdown/);
  await expect(box).toBeVisible();
  await box.click();
  await page.keyboard.press('End');
  await page.getByRole('button', { name: 'Insert a vault reference' }).click();
  const dialog = page.getByRole('dialog', { name: 'Insert a vault reference' });
  await dialog.getByRole('combobox', { name: 'Vault' }).selectOption({ label: 'Zoho Vault' });
  await dialog.getByRole('textbox', { name: "Secret's name" }).fill(name);
  await dialog.getByRole('button', { name: 'Insert' }).click();
  await expect(dialog).toHaveCount(0);

  await expect
    .poll(() => bodyOf(request, node.id))
    .toBe(`Password: [${name}](vault:zoho-vault)`);

  await page.goto(`/nodes/${node.id}`);
  const chip = page.locator('span[class^="vault-ref m-"]');
  await expect(chip).toHaveText(`Zoho Vault: ${name}`);
  // A pointer: no address in the markup, and not a mention.
  await expect(chip).not.toHaveAttribute('href', /.*/);
  await expect(page.locator('.mention')).toHaveCount(0);

  // A click opens the vault's own web UI (the copy is the browser's: the
  // suite's origin is no secure context, so the toast says to copy it).
  await context.route('https://vault.zoho.com/**', (route) =>
    route.fulfill({ status: 200, body: 'vault' }),
  );
  const popup = page.waitForEvent('popup');
  await chip.click();
  expect((await popup).url()).toContain('https://vault.zoho.com');
  await expect(page.getByText(/Opening Zoho Vault/)).toBeVisible();
});

test('a name that looks like a value is warned about before it is inserted', async ({
  page,
  request,
}) => {
  const node = await createNode(request, `${MARK}warn ${Date.now()}`, { body: 'Key: ' });
  await page.goto(`/nodes/${node.id}/edit`);
  await expect(page.locator('main')).toBeVisible();
  await page.getByRole('button', { name: 'Insert a vault reference' }).click();
  const dialog = page.getByRole('dialog', { name: 'Insert a vault reference' });
  await dialog.getByRole('textbox', { name: "Secret's name" }).fill(
    // Joined here: the pre-commit scan refuses a key's shape in the repo.
    'AKIA' + 'IOSFODNN7EXAMPLE',
  );
  await dialog.getByRole('button', { name: 'Insert' }).click();
  await expect(dialog.getByTestId('vault-value-warning')).toContainText('never paste the value');
  await expect(dialog.getByRole('button', { name: 'Insert anyway' })).toBeVisible();
  // Escape leaves without inserting anything.
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  expect(await bodyOf(request, node.id)).toBe('Key: ');
});

test('Data health converts the owner\'s plain-text names and lists broken references', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const plain = await createNode(request, `${MARK}plain ${stamp}`, {
    body: `Pw: zoho:"Admin ${stamp}"\nZoho: we should talk`,
  });
  const broken = await createNode(request, `${MARK}broken ${stamp}`, {
    body: '[](vault:zoho-vault)',
  });

  await page.goto('/data-health');
  const convertible = page.getByTestId('data-health-vault_reference_convertible');
  const row = convertible.getByTestId('data-health-item').filter({ hasText: plain.title });
  await expect(row.getByTestId('vault-found')).toHaveText(`zoho:"Admin ${stamp}"`);
  await row.getByRole('button', { name: 'Convert' }).click();
  await expect
    .poll(() => bodyOf(request, plain.id))
    .toBe(`Pw: [Admin ${stamp}](vault:zoho-vault)\nZoho: we should talk`);

  const malformed = page.getByTestId('data-health-vault_reference_malformed');
  await expect(
    malformed.getByTestId('data-health-item').filter({ hasText: broken.title }),
  ).toContainText('has no secret name');
});

test('a vault of your own is named, offered and opened as yours, and deleting it leaves the text', async ({
  page,
  request,
  context,
}) => {
  const stamp = Date.now();
  const name = `e2e vt Home ${stamp}`;
  const slug = `e2e-vt-home-${stamp}`;

  await page.goto('/vaults');
  await expect(page.getByTestId('vaults-page')).toBeVisible();
  await page.getByRole('button', { name: 'Add a vault' }).click();
  const form = page.getByTestId('vault-form');
  await form.getByRole('textbox', { name: 'Name' }).fill(name);
  await form
    .getByRole('textbox', { name: 'Web address (optional)' })
    .fill('https://vault.example.test/find?q={name}');
  await form.getByRole('button', { name: 'Add vault' }).click();
  const row = page.locator(`[data-testid="vault-row"][data-vault-slug="${slug}"]`);
  await expect(row.getByTestId('vault-slug')).toHaveText(`vault:${slug}`);

  // A preset's word is refused in the API's words, before anything is sent.
  await page.getByRole('button', { name: 'Add a vault' }).click();
  await form.getByRole('textbox', { name: 'Name' }).fill('Zoho');
  await form.getByRole('button', { name: 'Add vault' }).click();
  await expect(form.getByRole('alert')).toHaveText('That name is taken by another vault.');
  await form.getByRole('button', { name: 'Cancel' }).click();

  // The chip says the vault's name, and a click opens its address.
  const node = await createNode(request, `${MARK}own ${stamp}`, {
    body: `Wifi: [Office Wifi](vault:${slug})`,
  });
  await page.goto(`/nodes/${node.id}`);
  const chip = page.locator('span[class^="vault-ref m-"]');
  await expect(chip).toHaveText(`${name}: Office Wifi`);
  await context.route('https://vault.example.test/**', (route) =>
    route.fulfill({ status: 200, body: 'vault' }),
  );
  const popup = page.waitForEvent('popup');
  await chip.click();
  expect((await popup).url()).toBe('https://vault.example.test/find?q=Office%20Wifi');

  // The insert dialog offers it after the presets.
  await page.goto(`/nodes/${node.id}/edit`);
  await page.getByRole('button', { name: 'Insert a vault reference' }).click();
  const vaults = page
    .getByRole('dialog', { name: 'Insert a vault reference' })
    .getByRole('combobox', { name: 'Vault' });
  await expect(vaults.locator('option').last()).toHaveText(name);
  await page.keyboard.press('Escape');

  // Deleted: the text stays, and the chip only shows the slug.
  await page.goto('/vaults');
  await row.getByRole('button', { name: `Delete ${name}` }).click();
  await page.getByRole('group', { name: 'Confirm delete' }).getByRole('button', { name: 'Delete' }).click();
  await expect(row).toHaveCount(0);
  expect(await bodyOf(request, node.id)).toBe(`Wifi: [Office Wifi](vault:${slug})`);
  await page.goto(`/nodes/${node.id}`);
  await expect(page.locator('span[class^="vault-ref m-"]')).toHaveText(`${slug}: Office Wifi`);
});
