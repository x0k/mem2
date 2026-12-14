import { describe, expect, it } from "vitest";

import {
  ELSE,
  ENTRY_OUT,
  KEEP,
  MATCH,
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
          edge(domain.id, MATCH, "settle"),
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
            { id: "settle", kind: "settle", settleTo: "semantic", position: { x: 300, y: 100 } },
          ],
          [
            edge("entry", ENTRY_OUT, model.id),
            edge(model.id, KEEP, "settle"),
            edge(model.id, "demote", "settle"),
            edge(model.id, UNSURE, "settle"),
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
          { id: "settle", kind: "settle", settleTo: "semantic", position: { x: 200, y: 0 } },
        ],
        [
          edge("entry", ENTRY_OUT, a.id),
          edge(a.id, MATCH, b.id),
          edge(a.id, ELSE, b.id),
          edge(b.id, MATCH, a.id),
          edge(b.id, ELSE, "settle"),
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
    expect(policy.nodes[0]).toMatchObject({ domains: ["example.org", "docs.example.org"] });
    expect(policy.nodes[1]).toMatchObject({ prompt: "keep reference pages" });
    expect(policy.nodes[1]).not.toHaveProperty("model");
  });

  it("round-trips through the flow representation", () => {
    const policy = defaultPolicy();
    const flow = flowFromPolicy(policy);
    expect(policyFromFlow(flow.nodes, flow.edges)).toEqual(policy);
  });

  it("defaults to an explicit age check and a defer branch", () => {
    const policy = defaultPolicy();
    const age = policy.nodes.find((node) => node.kind === "age");
    const defer = policy.nodes.find((node) => node.id === "defer");
    expect(age).toMatchObject({ ageDays: 7, ageSince: "last_capture" });
    expect(defer).toMatchObject({ deferDays: 7 });
    expect(policy.edges).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ source: "entry", target: "age", sourceHandle: ENTRY_OUT }),
        expect.objectContaining({ source: "age", target: "settle", sourceHandle: MATCH }),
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
        { id: "settle", kind: "settle", settleTo: "semantic", position: { x: 300, y: 0 } },
      ],
      [
        edge("entry", ENTRY_OUT, visits.id),
        edge(visits.id, MATCH, age.id),
        edge(visits.id, ELSE, age.id),
        edge(age.id, MATCH, "settle"),
        edge(age.id, ELSE, "settle"),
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
        { id: "settle", kind: "settle", settleTo: "semantic", position: { x: 300, y: 0 } },
      ],
      [edge("entry", ENTRY_OUT, defer.id)],
    );
    expect(validatePolicy(deferred)).toEqual([]);
    defer.deferDays = 0;
    expect(validatePolicy(deferred).join("\n")).toContain("delay");
  });

  it("offers settle in the Add menu and accepts graphs with none or several", () => {
    expect(NODE_GROUPS.flatMap((group) => group.kinds)).toContain("settle");
    expect(newNode("settle", { x: 0, y: 0 })).toMatchObject({
      kind: "settle",
      settleTo: "semantic",
    });

    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const defer = newNode("defer", { x: 300, y: 0 });
    // No settle at all: every branch defers, so nothing is ever settled.
    expect(validatePolicy(graph([entry, defer], [edge("entry", ENTRY_OUT, defer.id)]))).toEqual([]);

    const extra = newNode("settle", { x: 300, y: 100 });
    expect(
      validatePolicy(graph([entry, defer, extra], [edge("entry", ENTRY_OUT, defer.id)])),
    ).toEqual([]);
  });

  it("accepts settling at full text as a third settle destination", () => {
    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const full = {
      id: "full",
      kind: "settle",
      settleTo: "full",
      position: { x: 300, y: 0 },
    } as const;
    const policy = graph([entry, full], [edge("entry", ENTRY_OUT, full.id)]);
    expect(validatePolicy(policy)).toEqual([]);
    expect(nodeSummary(full)).toBe("full text, kept");
    // Normalisation preserves `full`, and the canonical form keeps it
    // distinct from the default `semantic` (which is omitted).
    expect(normalisePolicy(policy).nodes[1]).toMatchObject({ settleTo: "full" });
    const semantic = graph(
      [entry, { ...full, settleTo: "semantic" as const }],
      [edge("entry", ENTRY_OUT, full.id)],
    );
    expect(canonicalPolicy(policy)).not.toBe(canonicalPolicy(semantic));
  });

  it("offers a remove terminal that deletes the whole document", () => {
    expect(NODE_GROUPS.flatMap((group) => group.kinds)).toContain("remove");
    const remove = newNode("remove", { x: 0, y: 0 });
    expect(remove).toMatchObject({ kind: "remove" });
    expect(outputsFor(remove)).toEqual([]);
    expect(nodeSummary(remove)).toBe("nothing survives");

    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const defer = newNode("defer", { x: 300, y: 100 });
    // A graph that only removes is valid, and an unreachable remove beside a
    // defer is inert, like an unused settle.
    expect(validatePolicy(graph([entry, remove], [edge("entry", ENTRY_OUT, remove.id)]))).toEqual(
      [],
    );
    expect(
      validatePolicy(graph([entry, defer, remove], [edge("entry", ENTRY_OUT, defer.id)])),
    ).toEqual([]);
  });

  it("labels the entry output as the start of every review", () => {
    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    expect(outputsFor(entry)).toEqual([{ id: ENTRY_OUT, label: "Start review" }]);
    expect(nodeSummary(entry)).toBe("the start of every review");
  });

  it("offers url, readability and settle nodes with mirror defaults", () => {
    const kinds = NODE_GROUPS.flatMap((group) => group.kinds);
    expect(kinds).toEqual(expect.arrayContaining(["url", "readability", "settle"]));
    expect(kinds).not.toContain("demote");
    expect(kinds).not.toContain("stub");

    const readability = newNode("readability", { x: 0, y: 0 });
    expect(readability).toMatchObject({ minChars: 0, minParagraphs: 2, maxLinkDensity: 55 });
    expect(newNode("url", { x: 0, y: 0 })).toMatchObject({ paths: [] });
    expect(nodeSummary(newNode("settle", { x: 0, y: 0 }))).toBe("URL, title, gist and vectors");
    const stub = newNode("settle", { x: 0, y: 0 });
    stub.settleTo = "stub";
    expect(nodeSummary(stub)).toBe("title, URL and gist only");
    expect(outputsFor(readability).map((output) => output.label)).toEqual([
      "Readable",
      "Not readable",
    ]);
    expect(outputsFor(newNode("settle", { x: 0, y: 0 }))).toEqual([]);
  });

  it("validates url parts and readability thresholds like the server", () => {
    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const url = newNode("url", { x: 100, y: 0 });
    const reads = newNode("readability", { x: 200, y: 0 });
    const settle = newNode("settle", { x: 300, y: 0 });
    settle.settleTo = "stub";
    const policy = graph(
      [entry, url, reads, settle],
      [
        edge("entry", ENTRY_OUT, url.id),
        edge(url.id, MATCH, reads.id),
        edge(url.id, ELSE, settle.id),
        edge(reads.id, MATCH, settle.id),
        edge(reads.id, ELSE, settle.id),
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

  it("validates category nodes like the server", () => {
    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const check = newNode("category", { x: 200, y: 0 });
    expect(check).toMatchObject({ categoryKind: "durability", categoryLabels: [] });
    const settle = newNode("settle", { x: 300, y: 0 });
    const defer = newNode("defer", { x: 300, y: 100 });
    const policy = graph(
      [entry, check, settle, defer],
      [
        edge("entry", ENTRY_OUT, check.id),
        edge(check.id, MATCH, settle.id),
        edge(check.id, ELSE, defer.id),
      ],
    );
    expect(outputsFor(check).map((output) => output.id)).toEqual([MATCH, ELSE]);
    expect(validatePolicy(policy).join("\n")).toContain("category label");

    check.categoryLabels = ["Ephemeral"];
    expect(validatePolicy(policy)).toEqual([]);
    expect(nodeSummary(check)).toBe("durability: Ephemeral");

    check.categoryKind = "mood";
    expect(validatePolicy(policy).join("\n")).toContain("category kind");
    check.categoryKind = "durability";
    check.categoryLabels = ["not a slug"];
    expect(validatePolicy(policy).join("\n")).toContain("category labels");

    // Normalisation lowercases like the server.
    check.categoryLabels = [" EPHEMERAL "];
    const normalised = normalisePolicy(policy);
    expect(normalised.nodes.find((node) => node.id === check.id)).toMatchObject({
      categoryLabels: ["ephemeral"],
    });
  });

  it("rejects unknown kinds and invalid model/age enum values", () => {
    const entry = { id: "entry", kind: "entry", position: { x: 0, y: 0 } } as const;
    const settle = {
      id: "settle",
      kind: "settle",
      settleTo: "semantic",
      position: { x: 300, y: 0 },
    } as const;
    const edges = [edge("entry", ENTRY_OUT, "settle")];

    const model = newNode("model", { x: 100, y: 0 });
    model.input = "everything" as never;
    const modelPolicy = graph(
      [entry, model, settle],
      [
        edge("entry", ENTRY_OUT, model.id),
        edge(model.id, KEEP, "settle"),
        edge(model.id, "demote", "settle"),
        edge(model.id, UNSURE, "settle"),
      ],
    );
    expect(validatePolicy(modelPolicy).join("\n")).toContain("metadata, gist or excerpt");

    const age = newNode("age", { x: 100, y: 0 });
    age.ageSince = "whenever" as never;
    const agePolicy = graph(
      [entry, age, settle],
      [
        edge("entry", ENTRY_OUT, age.id),
        edge(age.id, MATCH, "settle"),
        edge(age.id, ELSE, "settle"),
      ],
    );
    expect(validatePolicy(agePolicy).join("\n")).toContain("first or last capture");

    const bogus = { id: "bogus", kind: "teleport", position: { x: 100, y: 0 } } as never;
    expect(validatePolicy(graph([entry, bogus, settle], edges)).join("\n")).toContain(
      "unknown kind",
    );

    // Length limits count code points, matching the server's chars().count():
    // 2000 astral characters are 4000 UTF-16 units but 2000 characters.
    model.input = "gist";
    model.prompt = "😀".repeat(2000);
    expect(validatePolicy(modelPolicy)).toEqual([]);
    model.prompt = "😀".repeat(2001);
    expect(validatePolicy(modelPolicy).join("\n")).toContain("prompt is longer");

    // NaN scalars normalise to 0 instead of serialising as null.
    const visits = newNode("visits", { x: 0, y: 0 });
    visits.visits = Number.NaN;
    expect(normalisePolicy(graph([visits], [])).nodes[0]).toMatchObject({ visits: 0 });
  });

  it("canonicalises a flat-format default to the editor default", () => {
    // The former flat Node serialised every field on every node (zeros,
    // empty lists, nulls), while the editor's default graph only carries
    // what it sets. The canonical form must call them the same graph.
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
        settleTo: node.settleTo ?? "semantic",
        minChars: 0,
        // The server's Node::new values, present on every serialised node.
        minParagraphs: 2,
        maxLinkDensity: 55,
        input: "metadata",
        prompt: null,
        model: null,
      });
    }
    expect(canonicalPolicy(serverShaped)).toBe(canonicalPolicy(defaultPolicy()));

    const changed = defaultPolicy();
    const age = changed.nodes.find((node) => node.kind === "age");
    if (age?.kind === "age") age.ageDays = 8;
    expect(canonicalPolicy(changed)).not.toBe(canonicalPolicy(defaultPolicy()));
  });

  it("keeps a new node at the requested position", () => {
    const node = newNode("source", { x: 40, y: 60 });
    expect(node.kind).toBe("source");
    expect(node.position).toEqual({ x: 40, y: 60 });
  });
});
