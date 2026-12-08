import {
  test,
  expect,
  createProject,
  deleteNodesByPrefix,
  shareNode,
  E2E_SUBJECT,
  type APIRequestContext,
  type Page,
} from './fixtures';

/**
 * Mentions of people in a Project's Brief (#426, slice 2). Typing `@` in
 * any of the Brief's fields lists the author's own People; a pick puts
 * `@[name](person:id)` into the field. The Brief names the person (a link
 * for their owner); a token nobody may be named for shows as `@label`,
 * unresolved, and never as a raw token.
 *
 * Every person here has `MARK` in the name and every node starts with
 * `NODE`; `wipe` removes them for both identities before and after.
 */

const MARK = 'bmention';
const NODE = 'e2e bmention';
const newStamp = () => `${MARK}${Date.now()}`;

type Person = { id: string; display_name: string };
type Name = { person_id: string; display_name: string; mine: boolean };

const token = (p: Person) => `@[${p.display_name}](person:${p.id})`;

async function wipe(...identities: APIRequestContext[]) {
  for (const who of identities) {
    const people: Person[] = await (
      await who.post('/api/people/search', { data: { q: MARK, limit: 100 } })
    ).json();
    for (const p of people) await who.delete(`/api/people/${p.id}`);
    await deleteNodesByPrefix(who, NODE);
  }
}

test.beforeEach(async ({ request, otherRequest }) => wipe(request, otherRequest));
test.afterEach(async ({ request, otherRequest }) => wipe(request, otherRequest));

async function person(who: APIRequestContext, name: string): Promise<Person> {
  const made = await who.post('/api/people', { data: { display_name: name } });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

/** What `who` is told the node's Brief names. */
async function named(who: APIRequestContext, nodeId: string): Promise<Name[]> {
  const got = await who.get(`/api/nodes/${nodeId}/brief`);
  expect(got.ok()).toBeTruthy();
  return ((await got.json()) as { mentions?: Name[] } | null)?.mentions ?? [];
}

async function gotoNode(page: Page, id: string) {
  await page.goto(`/nodes/${id}`);
  await expect(page.getByTestId('node-brief')).toBeVisible({ timeout: 15_000 });
}

test('a Brief picks a person with @ in a point and names them', async ({ page, request }) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const project = await createProject(request, `${NODE} new ${stamp}`);

  await gotoNode(page, project.id);
  const section = page.getByTestId('node-brief');
  await section.getByTestId('brief-empty').getByRole('button', { name: 'Write brief' }).click();
  const editor = section.getByTestId('brief-editor');
  const points = editor.getByLabel('Points');
  await points.click();
  await points.pressSequentially(`Call @Ada ${stamp.slice(0, -3)}`);
  await expect(
    page.getByTestId('mention-picker').getByRole('option', { selected: true }),
  ).toContainText(ada.display_name);
  await points.press('Enter');
  await expect(page.getByTestId('mention-picker')).toHaveCount(0);
  await expect.poll(() => points.inputValue()).toContain(`Call ${token(ada)}`);
  await editor.getByRole('button', { name: 'Save' }).click();

  const brief = section.getByTestId('brief-points');
  await expect(brief.locator('a.mention')).toHaveText(ada.display_name);
  await expect(brief.locator('a.mention')).toHaveAttribute('href', `/people/${ada.id}`);
  await expect(section).not.toContainText('person:');
  expect(await named(request, project.id)).toEqual([
    { person_id: ada.id, display_name: ada.display_name, mine: true },
  ]);

  // The person's page lists where.
  const listed = await (await request.get(`/api/people/${ada.id}/mentions`)).json();
  expect(listed).toEqual([expect.objectContaining({ node_id: project.id, in_brief: true })]);
  await page.goto(`/people/${ada.id}`);
  await expect(
    page.getByTestId('mentioned-in-row').filter({ hasText: `${NODE} new ${stamp}` }),
  ).toContainText('Brief');
});

test('Enter on a person in the headline picks them and does not save', async ({
  page,
  request,
}) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const project = await createProject(request, `${NODE} headline ${stamp}`);

  await gotoNode(page, project.id);
  const section = page.getByTestId('node-brief');
  await section.getByTestId('brief-empty').getByRole('button', { name: 'Write brief' }).click();
  const editor = section.getByTestId('brief-editor');
  const headline = editor.getByLabel('Headline');
  await expect(headline).toBeFocused();
  await headline.pressSequentially(`Waiting on @Ada ${stamp.slice(0, -3)}`);
  await expect(
    page.getByTestId('mention-picker').getByRole('option', { selected: true }),
  ).toContainText(ada.display_name);
  await headline.press('Enter');
  await expect.poll(() => headline.inputValue()).toContain(`Waiting on ${token(ada)}`);
  await expect(editor).toBeVisible();

  await headline.press('ControlOrMeta+Enter');
  await expect(section.getByTestId('brief-headline').locator('a.mention')).toHaveText(
    ada.display_name,
  );
});

test('a token someone else typed in a Brief names nobody, and shows as @label', async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = newStamp();
  const ada = await person(request, `e2e Ada ${stamp}`);
  const project = await createProject(otherRequest, `${NODE} planted ${stamp}`);
  await shareNode(otherRequest, project.id, E2E_SUBJECT, 'editor');
  // The other identity types a token with the id of this one's person.
  const put = await otherRequest.put(`/api/nodes/${project.id}/brief`, {
    data: { pitch: `Call ${token(ada)}` },
  });
  expect(put.ok(), await put.text()).toBeTruthy();

  expect(await named(request, project.id)).toEqual([]);
  expect(await named(otherRequest, project.id)).toEqual([]);

  await gotoNode(page, project.id);
  const pitch = page.getByTestId('node-brief').getByTestId('brief-pitch');
  await expect(pitch.locator('.mention-unresolved')).toHaveText(`@${ada.display_name}`);
  await expect(pitch.locator('a.mention')).toHaveCount(0);
  await expect(pitch).not.toContainText('person:');
});
