import { test, expect, createProject, deleteNodesByPrefix, localISO } from './fixtures';
import type { APIRequestContext } from '@playwright/test';

/**
 * The debrief after a call (#457): one dialog, one save, for the note,
 * what we owe, what they owe and the Brief.
 */

// Projects, events and people of this spec all hold this mark.
const MARK = 'e2e db ';

async function wipe(request: APIRequestContext) {
  await deleteNodesByPrefix(request, MARK);
  const people: { id: string; display_name: string }[] = await (await request.get('/api/people')).json();
  for (const p of people.filter((p) => p.display_name.startsWith(MARK))) {
    await request.delete(`/api/people/${p.id}`);
  }
}

test.beforeEach(async ({ request }) => {
  await wipe(request);
});
test.afterEach(async ({ request }) => {
  await wipe(request);
});

async function pastCall(request: APIRequestContext, project: string, title: string, person: string) {
  const r = await request.post('/api/events', {
    data: { title, on_day: localISO(-1), at_time: null, label: 'call', body: null, node_id: project },
  });
  expect(r.ok()).toBeTruthy();
  const event = await r.json();
  const id = event.event?.id ?? event.id;
  expect((await request.put(`/api/events/${id}/people/${person}`)).ok()).toBeTruthy();
  return id as string;
}

test('a call is debriefed in one save, and the prep sheet shows what they owe', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}p ${stamp}`);
  const ada = await (
    await request.post('/api/people', { data: { display_name: `${MARK}Ada ${stamp}` } })
  ).json();
  const call = `${MARK}check-in ${stamp}`;
  await pastCall(request, project.id, call, ada.id);

  await page.goto(`/nodes/${project.id}`);
  const occurred = page.getByTestId('history-event').filter({ hasText: call });
  await occurred.getByRole('button', { name: `Debrief ${call}` }).click();
  const dialog = page.getByRole('dialog', { name: 'Debrief' });
  await expect(dialog.getByRole('heading')).toContainText(`Debrief: ${call}`);

  await dialog.getByRole('textbox', { name: 'What was said' }).fill('Pilot agreed in principle.');
  await dialog.getByRole('textbox', { name: 'What we owe' }).fill('Send the quote');
  await dialog.getByRole('textbox', { name: 'What they owe' }).fill('Signed NDA');
  const chooser = dialog.getByRole('combobox', { name: 'Who owes it' });
  // The call's People come first.
  await expect(chooser.locator('optgroup[label="On this call"] option')).toHaveText([ada.display_name]);
  await chooser.selectOption({ label: ada.display_name });
  await dialog.getByTestId('debrief-brief-toggle').check();
  await dialog.getByRole('textbox', { name: 'Where it stands' }).fill('Pilot in March');
  await dialog.getByTestId('debrief-save').click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText('Saved: a note, 1 task, 1 waiting, the Brief.')).toBeVisible();

  // All of it landed.
  const notes: { body: string }[] = await (await request.get(`/api/nodes/${project.id}/notes`)).json();
  expect(notes.some((n) => n.body.startsWith(`**Debrief: ${call}`))).toBeTruthy();
  const tasks: { title: string; status: string; id: string }[] = await (
    await request.get(`/api/nodes/${project.id}/tasks`)
  ).json();
  expect(tasks.map((t) => [t.title, t.status]).sort()).toEqual([
    ['Send the quote', 'open'],
    ['Signed NDA', 'waiting'],
  ]);
  const nda = tasks.find((t) => t.title === 'Signed NDA')!;
  const w = await (await request.get(`/api/tasks/${nda.id}/waiting`)).json();
  expect(w.since).toBe(localISO(-1));
  expect(w.on.name).toBe(ada.display_name);
  const brief = await (await request.get(`/api/nodes/${project.id}/brief`)).json();
  expect(brief.pitch).toBe('Pilot in March');

  // The page read it all again.
  await expect(page.locator(`[data-task-id="${nda.id}"]`)).toBeVisible();

  // The prep sheet lists what they owe, and offers to debrief the last call.
  await page.goto(`/nodes/${project.id}/prep`);
  // Waiting since the call, a day ago, on the person named.
  await expect(page.getByTestId('prep-waiting')).toHaveText(`Waiting on ${ada.display_name} · 1 day`);
  await expect(page.getByText('Signed NDA')).toBeVisible();
  await expect(page.getByTestId('prep-debrief')).toBeVisible();
});

test('what was typed is kept on the device until it is saved or discarded', async ({
  page,
  request,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${MARK}p ${stamp}`);
  const ada = await (
    await request.post('/api/people', { data: { display_name: `${MARK}Ada ${stamp}` } })
  ).json();
  const call = `${MARK}call ${stamp}`;
  await pastCall(request, project.id, call, ada.id);

  await page.goto(`/nodes/${project.id}`);
  const open = () =>
    page.getByTestId('history-event').filter({ hasText: call }).getByRole('button', { name: `Debrief ${call}` }).click();
  await open();
  const dialog = page.getByRole('dialog', { name: 'Debrief' });
  await dialog.getByRole('textbox', { name: 'What was said' }).fill('Half written');
  await dialog.getByRole('button', { name: 'Cancel' }).click();

  await page.reload();
  await open();
  await expect(dialog.getByTestId('debrief-restored')).toBeVisible();
  await expect(dialog.getByRole('textbox', { name: 'What was said' })).toHaveValue('Half written');
  // A "they owe" with nobody named is refused in the page, nothing sent.
  await dialog.getByRole('textbox', { name: 'What they owe' }).fill('Something');
  await dialog.getByTestId('debrief-save').click();
  await expect(dialog.getByTestId('debrief-error')).toHaveText('Choose who owes each thing they owe.');

  await dialog.getByRole('button', { name: 'Discard it' }).click();
  await expect(dialog).toHaveCount(0);
  await open();
  await expect(dialog.getByTestId('debrief-restored')).toHaveCount(0);
  await expect(dialog.getByRole('textbox', { name: 'What was said' })).toHaveValue('');
  const notes = await (await request.get(`/api/nodes/${project.id}/notes`)).json();
  expect(notes).toEqual([]);
});
