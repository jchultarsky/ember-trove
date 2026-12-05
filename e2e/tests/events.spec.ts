import {
  test,
  expect,
  createNode,
  createProject,
  deleteNodesByPrefix,
  localISO,
  shareNode,
  E2E_SUBJECT,
  type APIRequestContext,
} from './fixtures';

/**
 * Events (S11a, #379; ONTOLOGY §10, §11): something that happens, on a
 * Project or an Area or on no node.
 *
 * - An event on a node follows the node's rights; one on no node is its
 *   author's alone.
 * - What is still to come shows in a node's Events section; what has
 *   occurred shows in its History, by the reader's own calendar.
 */

type Listed = { id: string; title: string; may_edit: boolean; node_id: string | null };

/** In every fixture's title, so a crashed attempt leaves nothing behind. */
const MARK = 'e2e ev';
const NODE_PREFIX = 'e2e ev node ';

async function events(who: APIRequestContext): Promise<Listed[]> {
  const resp = await who.get(`/api/events?from=${localISO(-365)}&to=${localISO(430)}`);
  expect(resp.ok(), await resp.text()).toBeTruthy();
  return (await resp.json()).events;
}

async function wipe(who: APIRequestContext) {
  // The nodes first: their events go with them.
  await deleteNodesByPrefix(who, NODE_PREFIX);
  for (const e of (await events(who)).filter((e) => e.title.includes(MARK) && e.may_edit)) {
    await who.delete(`/api/events/${e.id}`);
  }
  const people: { id: string; display_name: string }[] = await (await who.get('/api/people?limit=500')).json();
  for (const p of people.filter((p) => p.display_name.includes(MARK))) {
    await who.delete(`/api/people/${p.id}`);
  }
  const captures: { id: string; body: string }[] = await (await who.get('/api/captures')).json();
  for (const c of captures.filter((c) => c.body.includes(MARK))) {
    await who.delete(`/api/captures/${c.id}`);
  }
}

async function addEvent(
  who: APIRequestContext,
  data: { title: string; on_day: string; node_id?: string; at_time?: string; body?: string },
): Promise<Listed> {
  const made = await who.post('/api/events', { data });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

test.beforeEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});
test.afterEach(async ({ request, otherRequest }) => {
  await wipe(request);
  await wipe(otherRequest);
});

test('an event is added, changed and deleted on the Events page', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const title = `${MARK} dentist ${stamp}`;
  await addEvent(request, { title: `${MARK} last week ${stamp}`, on_day: localISO(-7) });

  await page.goto('/events');
  const events = page.getByTestId('events-page');
  await expect(events.getByRole('heading', { name: 'Events' })).toBeVisible();
  // What has occurred is under Earlier, by this reader's own calendar.
  await expect(events.getByTestId('events-earlier').getByTestId('event-row')).toContainText(
    `${MARK} last week ${stamp}`,
  );

  await events.getByRole('button', { name: 'Add an event' }).click();
  const form = events.getByTestId('event-form');
  await expect(form.getByRole('textbox', { name: 'Title' })).toBeFocused();
  // Nothing typed: said, and nothing sent.
  await form.getByRole('button', { name: 'Add event' }).click();
  await expect(form.getByRole('alert')).toContainText('title is required');
  await form.getByRole('textbox', { name: 'Title' }).fill(title);
  await form.getByTestId('event-day').fill(localISO(3));
  await form.getByTestId('event-time').fill('14:30');
  await form.getByRole('textbox', { name: 'Kind (optional)' }).fill('appointment');
  await form.getByRole('textbox', { name: 'Notes (optional)' }).fill('bring the forms');
  await form.getByRole('button', { name: 'Add event' }).click();

  const row = events.getByTestId('events-upcoming').getByTestId('event-row').filter({ hasText: title });
  await expect(row).toHaveCount(1);
  await expect(events.getByTestId('event-form')).toHaveCount(0);
  // The time as written, whatever zone the browser is in.
  await expect(row.getByTestId('event-when')).toContainText('14:30');
  await expect(row.getByTestId('event-label')).toHaveText('appointment');
  await expect(row.getByTestId('event-text')).toHaveText('bring the forms');
  await expect(row.getByTestId('event-private')).toBeVisible();

  // Changed in place; Escape leaves it as it was.
  await row.getByRole('button', { name: `Edit ${title}` }).click();
  const edit = events.getByTestId('event-form');
  await edit.getByRole('textbox', { name: 'Title' }).fill(`${title} moved`);
  await edit.getByRole('textbox', { name: 'Title' }).press('Escape');
  await expect(events.getByTestId('event-form')).toHaveCount(0);
  await expect(row.getByTestId('event-title')).toHaveText(title);
  await row.getByRole('button', { name: `Edit ${title}` }).click();
  await events.getByTestId('event-form').getByRole('textbox', { name: 'Title' }).fill(`${title} moved`);
  await events.getByTestId('event-form').getByRole('textbox', { name: 'Title' }).press('ControlOrMeta+Enter');
  const moved = events.getByTestId('event-row').filter({ hasText: `${title} moved` });
  await expect(moved).toHaveCount(1);

  // Deleting asks first; Cancel keeps it.
  await moved.getByRole('button', { name: `Delete ${title} moved` }).click();
  await moved.getByRole('group', { name: 'Confirm delete' }).getByRole('button', { name: 'Cancel' }).click();
  await expect(moved).toHaveCount(1);
  await moved.getByRole('button', { name: `Delete ${title} moved` }).click();
  await moved.getByRole('group', { name: 'Confirm delete' }).getByRole('button', { name: 'Delete' }).click();
  await expect(events.getByTestId('event-row').filter({ hasText: title })).toHaveCount(0);
  expect((await events_of(request, title)).length).toBe(0);

  // Nothing typed went into a URL.
  expect(page.url()).not.toContain(stamp);
});

async function events_of(who: APIRequestContext, title: string) {
  return (await events(who)).filter((e) => e.title.includes(title));
}

test('a project shows what is coming in its Plan and what has occurred in History', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const project = await createProject(request, `${NODE_PREFIX}${stamp}`);
  const past = `${MARK} kickoff ${stamp}`;
  const coming = `${MARK} review ${stamp}`;
  await addEvent(request, { title: past, on_day: localISO(-2), node_id: project.id });

  await page.goto(`/nodes/${project.id}`);
  const section = page.getByTestId('node-plan');
  await expect(section.getByTestId('plan-empty')).toBeVisible();
  await expect(section.getByTestId('earlier-events-note')).toContainText('1 event earlier');

  // Added from the page: it goes on this node, with no node to choose.
  await section.getByRole('button', { name: 'Add an event or a milestone' }).click();
  const form = section.getByTestId('event-form');
  await expect(form.getByRole('combobox')).toHaveCount(0);
  await form.getByRole('textbox', { name: 'Title' }).fill(coming);
  await form.getByTestId('event-day').fill(localISO(5));
  await form.getByRole('button', { name: 'Add event' }).click();
  await expect(section.getByTestId('event-row')).toHaveCount(1);
  await expect(section.getByTestId('event-row')).toContainText(coming);
  const made = (await events_of(request, coming))[0];
  expect(made.node_id).toBe(project.id);

  // The past one is in History, and only there.
  const history = page.getByTestId('node-history');
  const occurred = history.getByTestId('history-event');
  await expect(occurred).toHaveCount(1);
  await expect(occurred).toContainText(past);
  await expect(history.getByText(coming)).toHaveCount(0);
  await expect(section.getByText(past)).toHaveCount(0);

  // Moved to a day that has passed, the coming one joins History.
  await section.getByRole('button', { name: `Edit ${coming}` }).click();
  await section.getByTestId('event-form').getByTestId('event-day').fill(localISO(-1));
  await section.getByTestId('event-form').getByRole('button', { name: 'Save' }).click();
  await expect(history.getByTestId('history-event')).toHaveCount(2);
  await expect(section.getByTestId('plan-empty')).toBeVisible();

  // One that did not happen is deleted from History itself.
  const wrong = history.getByTestId('history-event').filter({ hasText: past });
  await wrong.getByRole('button', { name: `Delete ${past}` }).click();
  await wrong.getByRole('group', { name: 'Confirm delete' }).getByRole('button', { name: 'Delete' }).click();
  await expect(history.getByTestId('history-event')).toHaveCount(1);

  // On the Events page it names its node, and is not "only you".
  await page.goto('/events');
  const row = page.getByTestId('event-row').filter({ hasText: coming });
  await expect(row.getByTestId('event-node')).toHaveText(`${NODE_PREFIX}${stamp}`);
  await expect(row.getByTestId('event-private')).toHaveCount(0);
});

test('an article has no Events section', async ({ page, request }) => {
  const article = await createNode(request, `${NODE_PREFIX}article ${Date.now()}`);
  await page.goto(`/nodes/${article.id}`);
  await expect(page.getByTestId('node-history')).toBeVisible();
  await expect(page.getByTestId('node-events')).toHaveCount(0);
  await expect(page.getByTestId('node-plan')).toHaveCount(0);
});

test('an area keeps its Events section, and has no Plan', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const area = await createNode(request, `${NODE_PREFIX}area ${stamp}`, { node_type: 'area' });
  const coming = `${MARK} open day ${stamp}`;
  await addEvent(request, { title: coming, on_day: localISO(4), node_id: area.id });
  await page.goto(`/nodes/${area.id}`);
  const section = page.getByTestId('node-events');
  await expect(section.getByTestId('event-row')).toContainText(coming);
  await expect(section.getByRole('button', { name: 'Add an event' })).toHaveCount(1);
  await expect(page.getByTestId('node-plan')).toHaveCount(0);
});

test('an event on a shared node is seen by its viewers, and one on no node by nobody else', async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = `${Date.now()}`;
  const theirs = await createProject(otherRequest, `${NODE_PREFIX}theirs ${stamp}`);
  await shareNode(otherRequest, theirs.id, E2E_SUBJECT, 'viewer');
  const shared = await addEvent(otherRequest, {
    title: `${MARK} shared ${stamp}`,
    on_day: localISO(2),
    node_id: theirs.id,
  });
  const secret = await addEvent(otherRequest, { title: `${MARK} secret ${stamp}`, on_day: localISO(2) });
  const missing = '00000000-0000-4000-8000-000000000000';

  // The API: the shared one is read and not written; the private one
  // reads exactly like an id that doesn't exist.
  const mine = await events(request);
  expect(mine.find((e) => e.id === shared.id)?.may_edit).toBe(false);
  expect(mine.find((e) => e.id === secret.id)).toBeUndefined();
  const gone = await request.get(`/api/events/${missing}`);
  const hidden = await request.get(`/api/events/${secret.id}`);
  expect(hidden.status()).toBe(404);
  expect(await hidden.json()).toEqual(await gone.json());
  expect((await request.delete(`/api/events/${secret.id}`)).status()).toBe(404);
  expect((await request.delete(`/api/events/${shared.id}`)).status()).toBe(403);
  // A viewer adds none to the node.
  expect(
    (await request.post('/api/events', { data: { title: 'x', on_day: localISO(1), node_id: theirs.id } })).status(),
  ).toBe(403);

  // The page: seen, with no control to change it or to add one.
  await page.goto(`/nodes/${theirs.id}`);
  const section = page.getByTestId('node-plan');
  const row = section.getByTestId('event-row');
  await expect(row).toContainText(`${MARK} shared ${stamp}`);
  await expect(row.getByRole('button', { name: /^(Edit|Delete) / })).toHaveCount(0);
  // Naming their own people on it is theirs to do, for themself alone.
  await expect(row.getByRole('button', { name: /^Add a person to / })).toHaveCount(1);
  await expect(section.getByRole('button', { name: 'Add an event or a milestone' })).toHaveCount(0);

  await page.goto('/events');
  await expect(page.getByTestId('event-row').filter({ hasText: `${MARK} shared ${stamp}` })).toHaveCount(1);
  await expect(page.getByText(`${MARK} secret ${stamp}`)).toHaveCount(0);

  // When the share ends, the event goes from the viewer's calendar.
  const grants: { id: string; subject_id: string }[] = await (
    await otherRequest.get(`/api/nodes/${theirs.id}/permissions`)
  ).json();
  const grant = grants.find((g) => g.subject_id === E2E_SUBJECT);
  expect(grant).toBeTruthy();
  expect((await otherRequest.delete(`/api/nodes/${theirs.id}/permissions/${grant!.id}`)).ok()).toBeTruthy();
  expect((await events(request)).find((e) => e.id === shared.id)).toBeUndefined();
  expect((await request.get(`/api/events/${shared.id}`)).status()).toBe(404);
});

test('the people on an event are each reader\u2019s own', async ({ page, request, otherRequest }) => {
  const stamp = `${Date.now()}`;
  const person = async (who: APIRequestContext, name: string) => {
    const made = await who.post('/api/people', { data: { display_name: name } });
    expect(made.status(), await made.text()).toBe(201);
    return (await made.json()) as { id: string };
  };
  const ada = await person(request, `${MARK} Ada ${stamp}`);
  const bea = await person(otherRequest, `${MARK} Bea ${stamp}`);
  const project = await createProject(request, `${NODE_PREFIX}${stamp}`);
  await shareNode(request, project.id, 'e2e-other-user', 'viewer');
  const title = `${MARK} review ${stamp}`;
  const event = await addEvent(request, { title, on_day: localISO(3), node_id: project.id });

  // Named from the row: it applies at once, and says who sees it.
  await page.goto(`/nodes/${project.id}`);
  const row = page.getByTestId('node-plan').getByTestId('event-row');
  await expect(row.getByTestId('event-person')).toHaveCount(0);
  await row.getByRole('button', { name: `Add a person to ${title}` }).click();
  await row.getByTestId('event-person-choice').selectOption({ label: `${MARK} Ada ${stamp}` });
  const chip = row.getByTestId('event-person');
  await expect(chip).toHaveCount(1);
  await expect(chip.getByRole('link')).toHaveText(`${MARK} Ada ${stamp}`);
  await expect(chip.getByRole('link')).toHaveAttribute('href', `/people/${ada.id}`);
  await expect(row.getByTestId('event-people-private')).toBeVisible();
  // Still there after a reload: it is stored, not page state.
  await page.reload();
  await expect(row.getByTestId('event-person')).toHaveCount(1);

  // The viewer of the shared node: sees the event and none of my people,
  // names their own, and neither of us is answered the other's.
  const theirs = async () => (await (await otherRequest.get(`/api/events/${event.id}`)).json()).people;
  const mine = async () => (await (await request.get(`/api/events/${event.id}`)).json()).people;
  expect(await theirs()).toEqual([]);
  expect((await otherRequest.put(`/api/events/${event.id}/people/${bea.id}`)).status()).toBe(200);
  expect(await theirs()).toEqual([{ person_id: bea.id, display_name: `${MARK} Bea ${stamp}` }]);
  expect(await mine()).toEqual([{ person_id: ada.id, display_name: `${MARK} Ada ${stamp}` }]);
  const listed = (await (await otherRequest.get(`/api/nodes/${project.id}/events`)).json()).events;
  expect(listed[0].people).toEqual([{ person_id: bea.id, display_name: `${MARK} Bea ${stamp}` }]);

  // My person is not theirs to name or to take off, and reads as missing.
  const missing = '00000000-0000-4000-8000-000000000000';
  const gone = await otherRequest.put(`/api/events/${event.id}/people/${missing}`);
  const foreign = await otherRequest.put(`/api/events/${event.id}/people/${ada.id}`);
  expect(foreign.status()).toBe(404);
  expect(await foreign.json()).toEqual(await gone.json());
  expect((await otherRequest.delete(`/api/events/${event.id}/people/${ada.id}`)).status()).toBe(404);
  expect(await mine()).toHaveLength(1);

  // Taken off from the row.
  await row.getByRole('button', { name: `Take ${MARK} Ada ${stamp} off ${title}` }).click();
  await expect(row.getByTestId('event-person')).toHaveCount(0);
  expect(await mine()).toEqual([]);
  expect(await theirs()).toHaveLength(1);
});

test('a person\u2019s page lists the events they are on, and only while their owner sees them', async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = `${Date.now()}`;
  const made = await request.post('/api/people', { data: { display_name: `${MARK} Cy ${stamp}` } });
  expect(made.status(), await made.text()).toBe(201);
  const cy = (await made.json()) as { id: string };

  // Nothing yet: said, not a blank.
  await page.goto(`/people/${cy.id}`);
  const section = page.getByTestId('person-events');
  await expect(section.getByTestId('no-person-events')).toBeVisible();

  // One of mine on no node, one on a node someone shares with me.
  const lunch = await addEvent(request, { title: `${MARK} lunch ${stamp}`, on_day: localISO(2) });
  const theirs = await createProject(otherRequest, `${NODE_PREFIX}theirs ${stamp}`);
  await shareNode(otherRequest, theirs.id, E2E_SUBJECT, 'viewer');
  const review = await addEvent(otherRequest, {
    title: `${MARK} review ${stamp}`,
    on_day: localISO(-3),
    node_id: theirs.id,
  });
  for (const e of [lunch, review]) {
    expect((await request.put(`/api/events/${e.id}/people/${cy.id}`)).status()).toBe(200);
  }

  await page.goto(`/people/${cy.id}`);
  const rows = section.getByTestId('event-row');
  // In calendar order: the earlier one first.
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0).getByTestId('event-title')).toHaveText(`${MARK} review ${stamp}`);
  await expect(rows.nth(1).getByTestId('event-title')).toHaveText(`${MARK} lunch ${stamp}`);
  // Someone else's event on a node I only view: no controls for me.
  await expect(rows.nth(0).getByRole('button', { name: `Edit ${MARK} review ${stamp}` })).toHaveCount(0);

  // Not another account's: the same 404 as a missing person.
  expect((await otherRequest.get(`/api/people/${cy.id}/events`)).status()).toBe(404);

  // The share ends: the event leaves my list.
  const grants: { id: string; subject_id: string }[] = await (
    await otherRequest.get(`/api/nodes/${theirs.id}/permissions`)
  ).json();
  for (const g of grants.filter((g) => g.subject_id === E2E_SUBJECT)) {
    expect((await otherRequest.delete(`/api/nodes/${theirs.id}/permissions/${g.id}`)).ok()).toBeTruthy();
  }
  await page.reload();
  await expect(rows).toHaveCount(1);
  await expect(rows.nth(0).getByTestId('event-title')).toHaveText(`${MARK} lunch ${stamp}`);
});

test('a capture becomes an event', async ({ page, request }) => {
  const stamp = `${Date.now()}`;
  const text = `${MARK} call the notary ${stamp}\nask about the deed`;
  await request.post('/api/captures', { data: { body: text } });

  await page.goto('/tasks/captures');
  const row = page.getByTestId('capture').filter({ hasText: `${MARK} call the notary ${stamp}` });
  await row.getByRole('button', { name: 'Convert capture' }).click();
  const dialog = page.getByRole('dialog', { name: 'Convert capture' });
  await dialog.getByRole('button', { name: 'Event', exact: true }).click();
  // The first line is the title, the rest its notes; the day starts as today.
  await expect(dialog.getByRole('textbox', { name: 'Event title' })).toHaveValue(
    `${MARK} call the notary ${stamp}`,
  );
  await expect(dialog.getByRole('textbox', { name: 'Notes' })).toHaveValue('ask about the deed');
  await expect(dialog.getByTestId('event-day')).toHaveValue(localISO(0));
  await dialog.getByTestId('event-day').fill(localISO(4));
  await dialog.getByRole('button', { name: 'Convert' }).click();

  await expect(row).toHaveCount(0);
  const toast = page.locator('[role="status"]').filter({ hasText: 'Made an event' });
  await toast.getByRole('button', { name: 'Open' }).click();
  await expect(page).toHaveURL(/\/events$/);
  const made = page.getByTestId('event-row').filter({ hasText: `${MARK} call the notary ${stamp}` });
  await expect(made.getByTestId('event-text')).toHaveText('ask about the deed');
});
