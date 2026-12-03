# **Implementation plan: personal memory search**

## **Goal**

Build a system that automatically captures information from different sources and makes it possible to find it later using natural-language search.

The initial product is **a search interface over captured personal information**, not a note-taking app, knowledge graph, or custom memory engine.

## **1. Define the MVP**

The user should be able to:

1. Capture information without manually creating notes.
2. Search using incomplete recollections or natural-language descriptions.
3. Find the original source.
4. Open the source or inspect the captured content.
5. Filter results by source and time.

Example:

> "I watched a video explaining how brushless motors control commutation."

The system should find the relevant video even if the user doesn't remember its title or creator.

**Out of scope initially:**

- Knowledge graphs.
- Manual note-taking and tagging.
- User-defined memory types.
- Social/group memory.
- Custom event sourcing.
- AI agents and proactive recommendations.

## **2. Evaluate existing memory engines**

Before writing backend infrastructure, compare existing projects.

Initial candidates:

- Mimir
- Copal
- Mem0
- Graphiti

Evaluate them against the actual requirements, not their feature lists.

| Requirement                   | Importance |
| ----------------------------- | ---------- |
| Self-hosted                   | Critical   |
| Small storage footprint       | Critical   |
| API for capturing content     | Critical   |
| Semantic search               | Critical   |
| Full-text search              | High       |
| Original source references    | Critical   |
| Multiple capture integrations | High       |
| Easy backup and migration     | High       |
| Multi-user support            | Later      |

The objective is to find one engine that can handle extraction, indexing, and retrieval without imposing unnecessary concepts.

## **3. Design the capture flow**

Start with a small number of capture sources rather than trying to capture everything.

Suggested order:

| Source         | Captured information                        | Priority |
| -------------- | ------------------------------------------- | -------- |
| Browser        | URLs, titles, page text, metadata           | 1        |
| YouTube        | URL, title, description, transcript         | 1        |
| Documents      | Text, metadata, file reference              | 2        |
| Desktop        | Application, window title, optional content | 3        |
| Email and chat | Messages and attachments                    | 3        |

The capture process should be automatic and require minimal user interaction.

A capture adapter should:

- Extract available content and metadata.
- Preserve the original URL or file reference.
- Submit content to the memory engine.
- Handle duplicate captures.
- Report failures without blocking other sources.

Initially, browser history and YouTube are enough to validate the concept.

## **4. Build the search interface**

[Why Danswer - the biggest open source project in Enterprise Search - uses Vespa | Vespa Blog](https://images.openai.com/static-rsc-4/7oo2HACkjwO02e9XDN67Fn-3i06Tee486-s9OrDRMkkeKkc0DCs37SJavBue-upeK0MXOeKuVHr8_vdqEwp4ERlGanBLrl0FF5XwYvnWtOrOAAGGCOIoLgTzkJqZsTM7a34CN7pRcnxD1HQlfR4gjX_CanD_Nymj75n45I4GhIE?purpose=inline)

[blog.vespa.ai](https://blog.vespa.ai/why-danswer-users-vespa/?utm_source=chatgpt.com)

The interface should be intentionally simple.

**Main search screen**

- One prominent natural-language search field.
- Recent searches.
- Search results with title, source, date and relevant excerpt.
- Direct link to the original source.

**Search refinements**

- Time range.
- Source type.
- Domain or application.

**Result details**

- Captured content or readable excerpt.
- Original URL.
- Capture date.
- Related search results, if supported by the engine.

Avoid building a dashboard, complex navigation, or manual organization features initially.

## **5. Technical architecture**

```
┌─────────────────────────────┐
│       Capture sources       │
│                             │
│ Browser   YouTube   Files   │
└──────────────┬──────────────┘
               │
               ▼
┌─────────────────────────────┐
│       Capture adapters      │
│                             │
│ Extract / Normalize / Submit│
└──────────────┬──────────────┘
               │
               ▼
┌─────────────────────────────┐
│      Existing memory engine │
│                             │
│ Content storage             │
│ Text extraction             │
│ Embeddings                  │
│ Full-text + semantic search │
└──────────────┬──────────────┘
               │
               ▼
┌─────────────────────────────┐
│          Search API         │
└──────────────┬──────────────┘
               │
               ▼
┌─────────────────────────────┐
│       Search interface      │
└─────────────────────────────┘
```

The application should own only:

- Capture configuration.
- User authentication, if not provided by the engine.
- Search interface.
- Minimal integration-specific metadata, if required.

Don't introduce a separate database until there's a concrete requirement.

## **6. Validate the system**

Before expanding capture sources, test it with real usage scenarios.

| Scenario                                          | Expected result                            |
| ------------------------------------------------- | ------------------------------------------ |
| Remember a video by its subject                   | Find the video                             |
| Remember a web page by an approximate description | Find the page                              |
| Search for an exact phrase                        | Find matching content                      |
| Search for something from several months ago      | Find it using time filters                 |
| Capture the same URL twice                        | Avoid unnecessary duplicates               |
| Reprocess captured content                        | Preserve the original source               |
| Restart the system                                | All captured information remains available |

Also measure:

- Storage consumption per captured item.
- RAM and CPU consumption.
- Capture latency.
- Search latency.
- Quality of semantic search.

## **7. Suggested milestones**

1. **Engine evaluation**

   Run existing candidates locally. Test capture API, search quality, storage footprint and data export.

2. **Capture prototype**

   Implement browser and YouTube capture. Verify automatic ingestion and deduplication.

3. **Search MVP**

   Build a minimal interface with semantic search, filters and source previews.

4. **Real-world testing**

   Use it for a few weeks. Collect examples of successful and unsuccessful retrievals.

5. **Expansion**

   Add document and desktop capture based on actual usage.

## **8. Decisions to postpone**

Don't decide these prematurely:

- Whether memory should be represented as events.
- Whether to introduce a knowledge graph.
- Whether users can share memories with groups.
- Whether to build custom extraction models.
- Whether to support multiple memory engines.
- Whether to add proactive reminders and recommendations.

These are potential extensions, not MVP requirements.

## **Definition of success**

The MVP succeeds if a user can forget where they encountered something, describe what they vaguely remember, and reliably find the original source.

That's the core problem to solve. Everything else should justify itself by improving that experience.

**Next step:** conduct a focused technical comparison of Mimir, Copal, Mem0 and other lightweight self-hosted alternatives, then select one for a working prototype.

