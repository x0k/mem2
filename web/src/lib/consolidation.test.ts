import { describe, expect, it } from "vitest";

import {
  ELSE,
  ENTRY_OUT,
  KEEP,
  MATCH,
  MAX_DEFER_DAYS,
  NODE_GROUPS,
  UNSURE,
  canonicalPolicy,
  defaultPolicy,
  flowFromPolicy,
  newNode,
  nodeSummary,
  normalisePolicy,
  outputsFor,
  policyFromFlow,
  validatePolicy,
  type Policy,
  type PolicyEdge,
} from "./consolidation.ts";

function edge(source: string, handle: string, target: string): PolicyEdge {
  return { id: `${source}-${handle}-${target}`, source, target, sourceHandle: handle };
}

function graph(nodes: Policy["nodes"], edges: PolicyEdge[]): Policy {
  return { version: 1, nodes, edges };
}

describe("consolidation policy", () => {
  it("accepts the built-in default", () => {
    expect(validatePolicy(defaultPolicy())).toEqual([]);
  });

  it("rejects a reachable condition with an unconnected output", () => {
    const flow = flowFromPolicy(defaultPolicy());
    const domain = newNode("domain", { x: 140, y: 140 });
    domain.domains = ["example.org"];
    const errors = validatePolicy(
      graph(
        [...flow.nodes.map((node) => node.data.node), domain],
        [
          { id: "entry-out-domain", source: "entry", target: domain.id, sourceHandle: ENTRY_OUT },
          edge(domain.id, MATCH, "demote"),
        ],
      ),
    );
    expect(errors.join("\n")).toContain("not connected");
  });

  it("does not mistake a converging branch for a loop", () => {
    const model = newNode("model", { x: 140, y: 140 });
    expect(
      validatePolicy(
        graph(
          [
            { id: "entry", kind: "entry", position: { x: 0, y: 0 } },
            model,
            { id: "demote", kind: "demote", position: { x: 300, y: 100 } },
          ],
          [
            edge("entry", ENTRY_OUT, model.id),
            edge(model.id, KEEP, "demote"),
            edge(model.id, "demote", "demote"),
            edge(model.id, UNSURE, "demote"),
          ],
        ),
      ),
    ).toEqual([]);
  });

  it("rejects a loop", () => {
    const a = newNode("domain", { x: 0, y: 0 });
    a.domains = ["example.org"];
    const b = newNode("domain", { x: 100, y: 0 });
    b.domains = ["example.net"];
    const errors = validatePolicy(
      graph(
        [
          { id: "entry", kind: "entry", position: { x: 0, y: 0 } },
          a,
          b,
          { id: "demote", kind: "demote", position: { x: 200, y: 0 } },
        ],
        [
          edge("entry", ENTRY_OUT, a.id),
          edge(a.id, MATCH, b.id),
          edge(a.id, ELSE, b.id),
          edge(b.id, MATCH, a.id),
          edge(b.id, ELSE, "demote"),
        ],
      ),
    );
    expect(errors.join("\n")).toContain("loops");
  });

  it("normalises domains, source types and prompts", () => {
    const domain = newNode("domain", { x: 0, y: 0 });
    domain.domains = [".Example.ORG", "example.org", " ", "docs.example.org"];
    const model = newNode("model", { x: 0, y: 0 });
    model.prompt = "  keep reference pages  ";
    model.model = "  ";
    const policy = normalisePolicy(graph([domain, model], []));
    expect(policy.nodes[0].domains).toEqual(["example.org", "docs.example.org"]);
    expect(policy.nodes[1].prompt).toBe("keep reference pages");
    expect(policy.nodes[1].model).toBeUndefined();
  });

  it("round-trips through the flow representation", () => {
    const policy = defaultPolicy();
    const flow = flowFromPolicy(policy);
    expect(policyFromFlow(flow.nodes, flow.edges)).toEqual(policy);
  });

  it("defaults to a verbatim hold, an explicit age check and a defer branch", () => {
    const policy = defaultPolicy();
    const verbatim = policy.nodes.find((node) => node.kind === "verbatim");
    const age = policy.nodes.find((node) => node.kind === "age");
    const defer = policy.nodes.find((node) => node.id === "defer");
    const hold = policy.nodes.find((node) => node.id === "hold");
    expect(verbatim).toBeDefined();
    expect(age?.ageDays).toBe(7);
    expect(age?.ageSince).toBe("last_capture");
    expect(defer?.deferDays).toBe(7);
    expect(hold?.deferDays).toBe(MAX_DEFER_DAYS);
    expect(policy.edges).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ source: "verbatim", target: "hold", sourceHandle: MATCH }),
        expect.objectContaining({ source: "verbatim", target: "age", sourceHandle: ELSE }),
        expect.objectContaining({ source: "age", target: "defer", sourceHandle: ELSE }),
      ]),
    );
  });

  it("requires a positive visits, age or defer threshold", () => {
    const visits = newNode("visits", { x: 0, y: 0 });
    const age = newNode("age", { x: 0, y: 0 });
    const policy = graph(
      [
        { id: "entry", kind: "entry", position: { x: 0, y: 0 } },
        visits,
        age,
        { id: "demote", kind: "demote", position: { x: 300, y: 0 } },
      ],
      [
        edge("entry", ENTRY_OUT, visits.id),
        edge(visits.id, MATCH, age.id),
        edge(visits.id, ELSE, age.id),
        edge(age.id, MATCH, "demote"),
        edge(age.id, ELSE, "demote"),
      ],
    );
    expect(validatePolicy(policy)).toEqual([]);

    visits.visits = 0;
    expect(validatePolicy(policy).join("\n")).toContain("visit count");
    visits.visits = 2;
    age.ageDays = 0;
    expect(validatePolicy(policy).join("\n")).toContain("age");

    const defer = newNode("defer", { x: 0, y: 0 });
    const deferred = graph(
      [
        { id: "entry", kind: "entry", position: { x: 0, y: 0 } },
        defer,
        { id: "demote", kind: "demote", position: { x: 300, y: 0 } },
      ],
      [edge("entry", ENTRY_OUT, defer.id)],
    );
    expect(validatePolicy(deferred)).toEqual([]);
    defer.deferDays = 0;
    expect(validatePolicy(deferred).join("\n")).toContain("delay");
  });

  it("offers demote in the Add menu and accepts graphs with none or several", () => {
    expect(NODE_GROUPS.flatMap((group) => group.kinds)).toContain("demote");
    expect(newNode("demote", { x: 0, y: 0 }).kind).toBe("demote");

    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const defer = newNode("defer", { x: 300, y: 0 });
    // No demote at all: every branch defers, so nothing is ever settled.
    expect(validatePolicy(graph([entry, defer], [edge("entry", ENTRY_OUT, defer.id)]))).toEqual([]);

    const extra = newNode("demote", { x: 300, y: 100 });
    expect(
      validatePolicy(graph([entry, defer, extra], [edge("entry", ENTRY_OUT, defer.id)])),
    ).toEqual([]);
  });

  it("labels the entry output as the start of every review", () => {
    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    expect(outputsFor(entry)).toEqual([{ id: ENTRY_OUT, label: "Start review" }]);
    expect(nodeSummary(entry)).toBe("the start of every review");
  });

  it("offers url, readability and stub nodes with mirror defaults", () => {
    const kinds = NODE_GROUPS.flatMap((group) => group.kinds);
    expect(kinds).toEqual(expect.arrayContaining(["url", "readability", "stub"]));

    const readability = newNode("readability", { x: 0, y: 0 });
    expect(readability).toMatchObject({ minChars: 0, minParagraphs: 2, maxLinkDensity: 55 });
    expect(newNode("url", { x: 0, y: 0 })).toMatchObject({ paths: [] });
    expect(newNode("stub", { x: 0, y: 0 }).kind).toBe("stub");
    expect(outputsFor(readability).map((output) => output.label)).toEqual([
      "Readable",
      "Not readable",
    ]);
    expect(outputsFor(newNode("stub", { x: 0, y: 0 }))).toEqual([]);
  });

  it("validates url parts and readability thresholds like the server", () => {
    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const url = newNode("url", { x: 100, y: 0 });
    const reads = newNode("readability", { x: 200, y: 0 });
    const stub = newNode("stub", { x: 300, y: 0 });
    const policy = graph(
      [entry, url, reads, stub],
      [
        edge("entry", ENTRY_OUT, url.id),
        edge(url.id, MATCH, reads.id),
        edge(url.id, ELSE, stub.id),
        edge(reads.id, MATCH, stub.id),
        edge(reads.id, ELSE, stub.id),
      ],
    );
    expect(validatePolicy(policy).join("\n")).toContain("URL part");

    url.paths = ["/blog/"];
    expect(validatePolicy(policy)).toEqual([]);

    reads.maxLinkDensity = 101;
    expect(validatePolicy(policy).join("\n")).toContain("link density");
    reads.maxLinkDensity = 55;
    reads.minParagraphs = -1;
    expect(validatePolicy(policy).join("\n")).toContain("paragraph");
  });

  it("canonicalises the server-shaped default to the editor default", () => {
    // The server serialises every Node field (zeros, empty lists, nulls),
    // while the editor's default graph only carries what it sets. The
    // canonical form must call them the same graph.
    const serverShaped = JSON.parse(JSON.stringify(defaultPolicy()));
    for (const node of serverShaped.nodes) {
      Object.assign(node, {
        label: node.label ?? null,
        domains: [],
        paths: [],
        sourceTypes: [],
        visits: 0,
        ageDays: node.ageDays ?? 0,
        ageSince: node.ageSince ?? "last_capture",
        deferDays: node.deferDays ?? 0,
        minChars: 0,
        minParagraphs: 0,
        maxLinkDensity: 0,
        input: "metadata",
        prompt: null,
        model: null,
      });
    }
    expect(canonicalPolicy(serverShaped)).toBe(canonicalPolicy(defaultPolicy()));

    const changed = defaultPolicy();
    const age = changed.nodes.find((node) => node.kind === "age");
    if (age) age.ageDays = 8;
    expect(canonicalPolicy(changed)).not.toBe(canonicalPolicy(defaultPolicy()));
  });

  it("keeps a new node at the requested position", () => {
    const node = newNode("source", { x: 40, y: 60 });
    expect(node.kind).toBe("source");
    expect(node.position).toEqual({ x: 40, y: 60 });
  });
});
