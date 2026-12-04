import { test, expect } from './fixtures';

/**
 * The Backup page marks the backups the server made after a release
 * ("Automatic"), of which only the newest 10 are kept (or the number an
 * admin chose, 2026-12-04), so an admin can tell them from their own
 * (2026-11-02). Stubbed like admin_users.spec.ts: no
 * bypass identity is an admin. The pruning itself is a pg test.
 */

const ME = '0a0a0a0a-0000-4000-8000-00000000000a';

function job(id: string, createdBy: string, comment: string, minutesAgo: number) {
  return {
    id,
    created_by: createdBy,
    created_at: new Date(Date.now() - minutesAgo * 60_000).toISOString(),
    size_bytes: 1024,
    s3_key: `backups/${id}.tar.gz`,
    node_count: 1,
    edge_count: 0,
    tag_count: 0,
    note_count: 0,
    task_count: 0,
    attachment_count: 0,
    comment,
  };
}

test('automatic backups carry a badge; an admin backup does not', async ({ page }) => {
  await page.route('**/api/auth/me', (route) =>
    route.fulfill({ json: { sub: ME, email: 'me@example.com', name: 'Me', roles: ['admin'] } }),
  );
  await page.route('**/api/admin/backups', (route) =>
    route.fulfill({
      json: [
        job('00000000-0000-4000-8000-0000000000a1', 'automatic', 'After the v9.9.9 deploy', 5),
        job('00000000-0000-4000-8000-0000000000b2', ME, 'before the upgrade', 60),
      ],
    }),
  );
  await page.goto('/admin/backup');
  const rows = page.getByTestId('backup-row');
  await expect(rows).toHaveCount(2, { timeout: 15_000 });

  const auto = rows.filter({ hasText: 'After the v9.9.9 deploy' });
  await expect(auto.getByTestId('automatic-badge')).toHaveText('Automatic');
  const mine = rows.filter({ hasText: 'before the upgrade' });
  await expect(mine.getByTestId('automatic-badge')).toHaveCount(0);
});

test('an admin chooses how many automatic backups are kept', async ({ page }) => {
  await page.route('**/api/auth/me', (route) =>
    route.fulfill({ json: { sub: ME, email: 'me@example.com', name: 'Me', roles: ['admin'] } }),
  );
  await page.route('**/api/admin/backups', (route) => route.fulfill({ json: [] }));
  let stored: number | null = null;
  const puts: unknown[] = [];
  const answer = () => ({
    automatic_kept: stored ?? 10,
    chosen: stored !== null,
    default_kept: 10,
  });
  await page.route('**/api/admin/backups/settings', async (route) => {
    if (route.request().method() === 'PUT') {
      const body = route.request().postDataJSON();
      puts.push(body);
      stored = body.automatic_kept;
    }
    await route.fulfill({ json: answer() });
  });
  await page.goto('/admin/backup');
  const section = page.getByTestId('automatic-backups');
  const now = section.getByTestId('automatic-kept-now');
  await expect(now).toHaveText('Keeping the newest 10 (the default).', { timeout: 15_000 });
  const field = section.getByLabel('Keep the newest');
  await expect(field).toHaveValue('10');
  await expect(section.getByRole('button', { name: /Use the default/ })).toHaveCount(0);

  // Out of range: said at once, and nothing is sent.
  await field.fill('0');
  await section.getByRole('button', { name: 'Save' }).click();
  await expect(section.getByRole('alert')).toHaveText(
    'Keep between 1 and 100 automatic backups.',
  );
  await expect(field).toHaveAttribute('aria-invalid', 'true');
  expect(puts).toEqual([]);

  await field.fill('3');
  await field.press('Enter');
  await expect(now).toHaveText('Keeping the newest 3.');
  expect(puts).toEqual([{ automatic_kept: 3 }]);
  await expect(section.getByRole('alert')).toHaveCount(0);

  await section.getByRole('button', { name: 'Use the default (10)' }).click();
  await expect(now).toHaveText('Keeping the newest 10 (the default).');
  await expect(field).toHaveValue('10');
  expect(puts).toEqual([{ automatic_kept: 3 }, { automatic_kept: null }]);
});

test('a failed read of the setting says so, and the list stays', async ({ page }) => {
  await page.route('**/api/auth/me', (route) =>
    route.fulfill({ json: { sub: ME, email: 'me@example.com', name: 'Me', roles: ['admin'] } }),
  );
  await page.route('**/api/admin/backups', (route) =>
    route.fulfill({ json: [job('00000000-0000-4000-8000-0000000000c3', ME, 'kept', 1)] }),
  );
  await page.route('**/api/admin/backups/settings', (route) => route.fulfill({ status: 500 }));
  await page.goto('/admin/backup');
  await expect(page.getByTestId('backup-row')).toHaveCount(1, { timeout: 15_000 });
  await expect(page.getByTestId('automatic-backups').getByTestId('load-error')).toContainText(
    'Couldn\u2019t load the automatic backup setting',
  );
});
