import { test, expect, createNode, deleteNodesByPrefix } from './fixtures';
import { closeSync, ftruncateSync, openSync, writeFileSync } from 'node:fs';

/**
 * Attachments on a node's page: a file that can't go says which one it
 * was and why, and the others still go.
 */

const MARK = 'e2e att ';

test.beforeEach(async ({ request }) => deleteNodesByPrefix(request, MARK));
test.afterEach(async ({ request }) => deleteNodesByPrefix(request, MARK));

test('a file over the limit is not sent and says so; a refused type gives its reason', async ({
  page,
  request,
}, testInfo) => {
  const node = await createNode(request, `${MARK}${Date.now()}`);
  // A file with no data in it: 50 MB and one byte.
  const big = testInfo.outputPath('film.mp4');
  const fd = openSync(big, 'w');
  ftruncateSync(fd, 50 * 1024 * 1024 + 1);
  closeSync(fd);
  const html = testInfo.outputPath('page.html');
  writeFileSync(html, '<p>hi</p>');
  const small = testInfo.outputPath('notes.txt');
  writeFileSync(small, 'hello');

  let sent = 0;
  page.on('request', (r) => {
    if (r.method() === 'POST' && r.url().endsWith(`/nodes/${node.id}/attachments`)) sent += 1;
  });
  await page.goto(`/nodes/${node.id}`);
  const section = page.getByTestId('node-attachments');
  await section.getByRole('button', { name: /Attachments/ }).click();
  await section.locator('input[type="file"]').setInputFiles([big, html, small]);
  await section.getByRole('button', { name: /Upload$/ }).click();

  const alert = section.getByRole('alert');
  await expect(alert).toContainText('film.mp4 (the file is over the 50 MB limit)');
  await expect(alert).toContainText("page.html (File type 'text/html' is not allowed)");
  await expect(section.getByText('notes.txt')).toBeVisible();
  expect(sent).toBe(2);
});
