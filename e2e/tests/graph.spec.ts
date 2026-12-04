import {
  test,
  expect,
  createNode,
  createProject,
  addTask,
  deleteNodesByPrefix,
  shareNode,
  type APIRequestContext,
  type Page,
} from './fixtures';

/**
 * Graph view — the largest UI surface (ui/src/components/graph_view.rs) and,
 * until this spec, entirely uncovered by e2e. Interaction model under test:
 *   - nodes render as SVG <g data-node-id> groups
 *   - double-click on a node navigates to its page (single click is reserved
 *     for edge-create mode)
 *   - "Add Edge" toolbar button → click source → click target → New Edge
 *     dialog → Create persists via POST /api/edges
 *   - "Orphans only" lens hides every node that has any edge
 *
 * Suite is sequential and shares one DB: every test creates uniquely-titled
 * nodes and deletes them (and their edges) in `finally`.
 */

/** The SVG group for one node on the canvas. */
const nodeG = (page: Page, id: string) => page.locator(`g[data-node-id="${id}"]`);

/**
 * Interact with a node via dispatchEvent rather than a positional click:
 * Playwright's actionability machinery (scroll-into-view + stability checks)
 * hangs on SVG canvas children, so real-mouse clicks time out. The events
 * still run the app's own on:click / on:dblclick handlers on the group.
 */
const dispatchOnNode = (page: Page, id: string, event: 'click' | 'dblclick') =>
  nodeG(page, id).dispatchEvent(event);

/** Wait until the graph canvas is interactive (toolbar rendered after load). */
async function gotoGraph(page: Page) {
  await page.goto('/graph');
  // exact: graph nodes are role=button too, and a node title containing
  // "fit" would otherwise make this a strict-mode violation.
  await expect(page.getByRole('button', { name: 'Fit', exact: true })).toBeVisible();
}

test.describe('graph view', () => {
  test('loads in one request, without bodies, and still previews on hover', async ({
    page,
    request,
  }) => {
    // Performance P1: the graph used to page through every node's full
    // body, then fetch edges and positions, one after another.
    const stamp = Date.now();
    const node = await createNode(request, `e2e graph slim ${stamp}`, {
      body: `# A heading\n\nThe preview line ${stamp} for the graph.`,
    });
    const apiCalls: string[] = [];
    page.on('request', (r) => {
      const u = new URL(r.url());
      if (u.pathname.startsWith('/api/') && r.method() === 'GET') apiCalls.push(u.pathname);
    });
    try {
      await gotoGraph(page);
      await expect(nodeG(page, node.id)).toBeVisible();
      expect(apiCalls.filter((p) => p === '/api/graph')).toHaveLength(1);
      expect(
        apiCalls.filter((p) => p === '/api/nodes' || p === '/api/edges' || p === '/api/graph/positions'),
      ).toEqual([]);
      const resp = await request.get('/api/graph');
      expect(resp.ok()).toBeTruthy();
      const data = await resp.json();
      const mine = data.nodes.find((n: { id: string }) => n.id === node.id);
      expect(mine).toBeTruthy();
      expect(mine.body).toBeUndefined();
      expect(mine.preview).toBe(`The preview line ${stamp} for the graph.`);

      // The hover card shows the preview (SVG: dispatch, don't click; e2e.md).
      await nodeG(page, node.id).dispatchEvent('mouseover');
      await expect(page.getByText(`The preview line ${stamp} for the graph.`)).toBeVisible();
    } finally {
      await request.delete(`/api/nodes/${node.id}`);
    }
  });

  test('renders created nodes on the canvas', async ({ page, request }) => {
    const stamp = Date.now();
    const a = await createNode(request, `e2e graph a ${stamp}`);
    const b = await createNode(request, `e2e graph b ${stamp}`);
    try {
      await gotoGraph(page);
      await expect(nodeG(page, a.id)).toBeVisible();
      await expect(nodeG(page, b.id)).toBeVisible();
    } finally {
      await request.delete(`/api/nodes/${a.id}`);
      await request.delete(`/api/nodes/${b.id}`);
    }
  });

  test('a node is keyboard-focusable, labelled, and Enter opens it', async ({ page, request }) => {
    // Keyboard/a11y baseline (keyboard phase 3): nodes are focusable buttons
    // with an accessible name, show a focus ring, and activate on Enter.
    const title = `e2e graph kbd ${Date.now()}`;
    const node = await createNode(request, title);
    try {
      await gotoGraph(page);
      const g = nodeG(page, node.id);
      await expect(g).toBeVisible();
      await expect(g).toHaveAttribute('role', 'button');
      await expect(g).toHaveAttribute('tabindex', '0');
      await expect(g).toHaveAttribute('aria-label', new RegExp(title));

      // Focusing the node adds the focus ring (article shape circle + ring = 2).
      await g.focus();
      await expect(g.locator('circle')).toHaveCount(2);

      // Enter activates → opens the node page.
      await page.keyboard.press('Enter');
      await expect(page).toHaveURL(new RegExp(`/nodes/${node.id}`));
    } finally {
      await request.delete(`/api/nodes/${node.id}`);
    }
  });

  test('auto-arrange clusters a star around its hub, not in rows', async ({ page, request }) => {
    // Regression for the BFS-row layout: arranging a hub with satellites must
    // produce a ring (spread in BOTH axes), keep satellites within spring
    // range of the hub, and persist the result via the batch positions API.
    const stamp = Date.now();
    const hub = await createNode(request, `e2e cluster hub ${stamp}`);
    const sats = [];
    for (let i = 0; i < 6; i++) sats.push(await createNode(request, `e2e cluster sat${i} ${stamp}`));
    const edgeIds: string[] = [];
    try {
      for (const s of sats) {
        const r = await request.post('/api/edges', {
          data: { source_id: hub.id, target_id: s.id, edge_type: 'references' },
        });
        expect(r.ok()).toBeTruthy();
        edgeIds.push((await r.json()).id);
      }

      await gotoGraph(page);
      await expect(nodeG(page, hub.id)).toBeVisible();
      await page.getByRole('button', { name: 'Auto-arrange' }).click();

      // Arrange saves every position in one batch; poll until ours land.
      const ids = [hub.id, ...sats.map((s) => s.id)];
      await expect
        .poll(
          async () => {
            const saved = await (await request.get('/api/graph/positions')).json();
            return ids.filter((id) => saved.some((p: { node_id: string }) => p.node_id === id))
              .length;
          },
          { timeout: 15_000 },
        )
        .toBe(ids.length);

      const saved = await (await request.get('/api/graph/positions')).json();
      const pos = new Map<string, { x: number; y: number }>(
        saved.map((p: { node_id: string; x: number; y: number }) => [p.node_id, p]),
      );
      const h = pos.get(hub.id)!;
      const satPos = sats.map((s) => pos.get(s.id)!);

      // Every satellite within spring range of the hub (ring band).
      for (const p of satPos) {
        const d = Math.hypot(p.x - h.x, p.y - h.y);
        expect(d).toBeGreaterThan(100);
        expect(d).toBeLessThan(700);
      }
      // A row collapses one axis; a ring spreads both.
      const stddev = (vals: number[]) => {
        const mean = vals.reduce((a, b) => a + b, 0) / vals.length;
        return Math.sqrt(vals.reduce((a, v) => a + (v - mean) ** 2, 0) / vals.length);
      };
      expect(stddev(satPos.map((p) => p.x))).toBeGreaterThan(40);
      expect(stddev(satPos.map((p) => p.y))).toBeGreaterThan(40);
      // Minimum readable spacing between all pairs.
      const all = [h, ...satPos];
      for (let a = 0; a < all.length; a++)
        for (let b = a + 1; b < all.length; b++)
          expect(Math.hypot(all[a].x - all[b].x, all[a].y - all[b].y)).toBeGreaterThan(60);
    } finally {
      for (const id of edgeIds) await request.delete(`/api/edges/${id}`);
      await request.delete(`/api/nodes/${hub.id}`);
      for (const s of sats) await request.delete(`/api/nodes/${s.id}`);
    }
  });

  test('Fit brings far-away content into the viewport', async ({ page, request }) => {
    // Regression: Fit used to hard-reset to 100%/origin, which could leave a
    // clustered layout entirely off-screen. It must now frame the content.
    const stamp = Date.now();
    const a = await createNode(request, `e2e frame far-a ${stamp}`);
    const b = await createNode(request, `e2e frame far-b ${stamp}`);
    try {
      // Park both nodes far outside the default 100%/origin viewport.
      for (const [n, x, y] of [
        [a, 2600, 1700],
        [b, 3000, 1900],
      ] as const) {
        const r = await request.put(`/api/graph/positions/${n.id}`, { data: { x, y } });
        expect(r.ok()).toBeTruthy();
      }

      await gotoGraph(page);
      const viewport = page.viewportSize()!;
      // Sanity: at the default transform the nodes are off-screen.
      const before = await nodeG(page, a.id).boundingBox();
      expect(before && before.x < viewport.width && before.y < viewport.height).toBeFalsy();

      await page.getByRole('button', { name: 'Fit', exact: true }).click();
      // Assert on the node glyph (the article circle), not the whole <g>:
      // these machine-generated titles are far wider than any real-world
      // label and would poke past the fit padding by design.
      for (const n of [a, b]) {
        const box = await nodeG(page, n.id).locator('circle').first().boundingBox();
        expect(box).toBeTruthy();
        expect(box!.x).toBeGreaterThanOrEqual(0);
        expect(box!.y).toBeGreaterThanOrEqual(0);
        expect(box!.x + box!.width).toBeLessThanOrEqual(viewport.width);
        expect(box!.y + box!.height).toBeLessThanOrEqual(viewport.height);
      }
    } finally {
      await request.delete(`/api/nodes/${a.id}`);
      await request.delete(`/api/nodes/${b.id}`);
    }
  });

  test('touch: drag moves a node and persists; tap opens it', async ({ page, request }) => {
    // Touch support regression: before this, the canvas touchstart's
    // preventDefault suppressed ALL synthesized clicks, leaving graph nodes
    // completely inert on touch devices (pan/zoom only). Touch events are
    // constructed in-page — Playwright's dispatchEvent JSON can't express
    // Touch objects.
    const stamp = Date.now();
    const dragee = await createNode(request, `e2e touch drag ${stamp}`);
    const tappee = await createNode(request, `e2e touch tap ${stamp}`);
    const fireTouch = ([id, moves]: [string, [number, number][]]) => {
      const g = document.querySelector(`g[data-node-id="${id}"]`)!;
      const fire = (type: string, x: number, y: number) => {
        const touch = new Touch({ identifier: 1, target: g, clientX: x, clientY: y });
        const end = type === 'touchend';
        g.dispatchEvent(
          new TouchEvent(type, {
            bubbles: true,
            cancelable: true,
            touches: end ? [] : [touch],
            targetTouches: end ? [] : [touch],
            changedTouches: [touch],
          }),
        );
      };
      const r = g.getBoundingClientRect();
      let [x, y] = [r.x + r.width / 2, r.y + r.height / 2];
      fire('touchstart', x, y);
      for (const [dx, dy] of moves) fire('touchmove', (x += dx), (y += dy));
      fire('touchend', x, y);
    };
    try {
      await gotoGraph(page);
      await expect(nodeG(page, dragee.id)).toBeVisible();

      // Drag by touch: position lands in the DB via the drag-end save.
      await page.evaluate(fireTouch, [dragee.id, [[60, 40], [60, 40]]] as [
        string,
        [number, number][],
      ]);
      await expect
        .poll(async () => {
          const saved = await (await request.get('/api/graph/positions')).json();
          return saved.some((p: { node_id: string }) => p.node_id === dragee.id);
        })
        .toBe(true);
      // A drag must NOT navigate.
      await expect(page).toHaveURL(/\/graph$/);

      // Tap (no movement) opens the node page.
      await page.evaluate(fireTouch, [tappee.id, []] as [string, [number, number][]]);
      await expect(page).toHaveURL(new RegExp(`/nodes/${tappee.id}`));
    } finally {
      await request.delete(`/api/nodes/${dragee.id}`);
      await request.delete(`/api/nodes/${tappee.id}`);
    }
  });

  test('double-click on a node opens its page', async ({ page, request }) => {
    const title = `e2e graph nav ${Date.now()}`;
    const node = await createNode(request, title);
    try {
      await gotoGraph(page);
      await dispatchOnNode(page, node.id, 'dblclick');
      await expect(page).toHaveURL(new RegExp(`/nodes/${node.id}`));
      await expect(page.getByText(title).first()).toBeVisible();
    } finally {
      await request.delete(`/api/nodes/${node.id}`);
    }
  });

  test('creates an edge through Add Edge mode', async ({ page, request }) => {
    const stamp = Date.now();
    const src = await createNode(request, `e2e edge src ${stamp}`);
    const tgt = await createNode(request, `e2e edge tgt ${stamp}`);
    let edgeId: string | undefined;
    try {
      await gotoGraph(page);
      await page.getByRole('button', { name: 'Add Edge' }).click();

      // First click selects the source (amber dashed ring appears inside the
      // group), second click opens the New Edge dialog.
      await dispatchOnNode(page, src.id, 'click');
      await expect(nodeG(page, src.id).locator('circle')).toHaveCount(2);
      await dispatchOnNode(page, tgt.id, 'click');

      await expect(page.getByRole('heading', { name: 'New Edge' })).toBeVisible();
      await page.getByRole('button', { name: 'Create' }).click();
      await expect(page.getByRole('heading', { name: 'New Edge' })).not.toBeVisible();

      // Server state — not just the UI.
      const edges = await (await request.get('/api/edges')).json();
      const created = edges.find(
        (e: { source_id: string; target_id: string }) =>
          e.source_id === src.id && e.target_id === tgt.id,
      );
      expect(created).toBeTruthy();
      expect(created.edge_type).toBe('references');
      edgeId = created.id;
    } finally {
      if (edgeId) await request.delete(`/api/edges/${edgeId}`);
      await request.delete(`/api/nodes/${src.id}`);
      await request.delete(`/api/nodes/${tgt.id}`);
    }
  });

  test('orphans-only lens hides linked nodes', async ({ page, request }) => {
    const stamp = Date.now();
    const a = await createNode(request, `e2e lens linked-a ${stamp}`);
    const b = await createNode(request, `e2e lens linked-b ${stamp}`);
    const orphan = await createNode(request, `e2e lens orphan ${stamp}`);
    let edgeId: string | undefined;
    try {
      const created = await request.post('/api/edges', {
        data: { source_id: a.id, target_id: b.id, edge_type: 'references' },
      });
      expect(created.ok()).toBeTruthy();
      edgeId = (await created.json()).id;

      await gotoGraph(page);
      await expect(nodeG(page, a.id)).toBeVisible();
      await expect(nodeG(page, orphan.id)).toBeVisible();

      await page.getByRole('button', { name: 'Orphans only' }).click();
      await expect(nodeG(page, orphan.id)).toBeVisible();
      await expect(nodeG(page, a.id)).not.toBeVisible();
      await expect(nodeG(page, b.id)).not.toBeVisible();

      // Toggle back (button text now carries the checkmark).
      await page.getByRole('button', { name: /Orphans only/ }).click();
      await expect(nodeG(page, a.id)).toBeVisible();
    } finally {
      if (edgeId) await request.delete(`/api/edges/${edgeId}`);
      await request.delete(`/api/nodes/${a.id}`);
      await request.delete(`/api/nodes/${b.id}`);
      await request.delete(`/api/nodes/${orphan.id}`);
    }
  });
});

/**
 * People, Companies and Tasks in the graph (S13, #390; ONTOLOGY §6).
 * The caller's own People and Companies only; tasks still to do follow
 * their node, hidden until the legend shows them; a dragged one keeps its
 * place in the caller's own graph.
 */
test.describe('the mixed graph', () => {
  const MARK = 'e2e gx';
  type Named = { id: string; display_name?: string; name?: string; title?: string };

  async function wipe(who: APIRequestContext) {
    const people: Named[] = await (await who.post('/api/people/search', { data: { q: MARK, limit: 500 } })).json();
    for (const p of people) await who.delete(`/api/people/${p.id}`);
    const companies: Named[] = await (await who.get('/api/companies')).json();
    for (const c of companies.filter((c) => c.name?.includes(MARK))) await who.delete(`/api/companies/${c.id}`);
    await deleteNodesByPrefix(who, `${MARK} node `);
  }

  test.beforeEach(async ({ request, otherRequest }) => {
    await wipe(request);
    await wipe(otherRequest);
  });
  test.afterEach(async ({ request, otherRequest }) => {
    await wipe(request);
    await wipe(otherRequest);
  });

  const vertex = (page: Page, kind: string, id: string) =>
    page.locator(`g[data-vertex-kind="${kind}"][data-vertex-id="${id}"]`);

  test('draws the caller’s own people and companies, and tasks behind the legend', async ({
    page,
    request,
    otherRequest,
  }) => {
    const stamp = Date.now();
    const project = await createProject(request, `${MARK} node ${stamp}`);
    await shareNode(request, project.id, 'e2e-other-user');
    const ada = await (await request.post('/api/people', { data: { display_name: `${MARK} Ada ${stamp}` } })).json();
    const acme = await (await request.post('/api/companies', { data: { name: `${MARK} Acme ${stamp}` } })).json();
    expect(
      (await request.post(`/api/nodes/${project.id}/people`, { data: { person_id: ada.id, role: 'Lead' } })).ok(),
    ).toBeTruthy();
    expect((await request.put(`/api/people/${ada.id}/companies/${acme.id}`, { data: { title: 'CTO' } })).ok()).toBeTruthy();
    const ship = await addTask(request, project.id, { title: `${MARK} ship ${stamp}` });
    const old = await addTask(request, project.id, { title: `${MARK} old ${stamp}` });
    expect((await request.patch(`/api/tasks/${old.id}`, { data: { status: 'done' } })).ok()).toBeTruthy();
    const bob = await (await otherRequest.post('/api/people', { data: { display_name: `${MARK} Bob ${stamp}` } })).json();

    type Graph = {
      people: { id: string }[];
      companies: { id: string }[];
      tasks: { id: string }[];
      links: { kind: string; from: string; to: string; label: string | null }[];
      vertex_positions: { kind: string; id: string }[];
    };
    const graph = async (who: APIRequestContext): Promise<Graph> => {
      const resp = await who.get('/api/graph');
      expect(resp.ok()).toBeTruthy();
      return resp.json();
    };

    // The owner: their person, company and the task still to do, linked.
    const mine = await graph(request);
    expect(mine.people.map((p) => p.id)).toContain(ada.id);
    expect(mine.companies.map((c) => c.id)).toContain(acme.id);
    const taskIds = mine.tasks.map((t) => t.id);
    expect(taskIds).toContain(ship.id);
    expect(taskIds).not.toContain(old.id);
    const links = mine.links.filter((l) => [ada.id, ship.id].includes(l.from));
    expect(links).toEqual(
      expect.arrayContaining([
        { kind: 'member', from: ada.id, to: project.id, label: 'Lead' },
        { kind: 'works_at', from: ada.id, to: acme.id, label: 'CTO' },
        { kind: 'task_of', from: ship.id, to: project.id, label: null },
      ]),
    );

    // The sharee: the Project's task, none of its owner's people.
    const theirs = await graph(otherRequest);
    expect(theirs.tasks.map((t) => t.id)).toContain(ship.id);
    expect(theirs.people.map((p) => p.id)).toEqual(expect.arrayContaining([bob.id]));
    expect(JSON.stringify(theirs.people)).not.toContain(ada.id);
    expect(JSON.stringify(theirs.companies)).not.toContain(acme.id);
    expect(JSON.stringify(theirs.links)).not.toContain(ada.id);

    // The page.
    await gotoGraph(page);
    await expect(vertex(page, 'person', ada.id)).toBeVisible();
    await expect(vertex(page, 'person', ada.id)).toHaveAttribute('aria-label', `Person: ${MARK} Ada ${stamp}`);
    await expect(vertex(page, 'company', acme.id)).toBeVisible();
    await expect(vertex(page, 'person', bob.id)).toHaveCount(0);
    await expect(page.locator(`g[data-link-kind="member"] title`, { hasText: 'Lead' })).toHaveCount(1);
    // Tasks start hidden; the legend shows them.
    await expect(vertex(page, 'task', ship.id)).toHaveCount(0);
    await page.getByRole('button', { name: /^Tasks/ }).click();
    await expect(vertex(page, 'task', ship.id)).toBeVisible();
    await expect(vertex(page, 'task', old.id)).toHaveCount(0);
    await expect(page.locator(`g[data-link-kind="task_of"]`).first()).toBeAttached();

    // A dragged person keeps the place, in the caller's own graph.
    await page.evaluate(
      ([id]) => {
        const g = document.querySelector(`g[data-vertex-id="${id}"]`)!;
        const r = g.getBoundingClientRect();
        let [x, y] = [r.x + r.width / 2, r.y + r.height / 2];
        const fire = (type: string) => {
          const touch = new Touch({ identifier: 1, target: g, clientX: x, clientY: y });
          const end = type === 'touchend';
          g.dispatchEvent(
            new TouchEvent(type, {
              bubbles: true,
              cancelable: true,
              touches: end ? [] : [touch],
              targetTouches: end ? [] : [touch],
              changedTouches: [touch],
            }),
          );
        };
        fire('touchstart');
        x += 70;
        y += 30;
        fire('touchmove');
        fire('touchend');
      },
      [ada.id],
    );
    await expect
      .poll(async () => (await graph(request)).vertex_positions.some((p) => p.kind === 'person' && p.id === ada.id))
      .toBe(true);
    await expect(page).toHaveURL(/\/graph$/);
    expect((await graph(otherRequest)).vertex_positions).toEqual([]);

    // Opening a company goes to its page.
    await vertex(page, 'company', acme.id).dispatchEvent('dblclick');
    await expect(page).toHaveURL(new RegExp(`/companies/${acme.id}`));
  });
});
