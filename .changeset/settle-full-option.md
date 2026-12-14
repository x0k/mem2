---
default: patch
---

# Settle document can now settle at full text

The retention graph's Settle document terminal gains a third destination, `full`: the document keeps its complete text and the review closes with no further review scheduled (the existing `Outcome::Keep` worker path). Previously the only way to express "keep at full indefinitely" in the graph was a Defer node set to the 36,500-day maximum, which still scheduled a far-future review; a model node's `keep` answer also had no honest terminal to land on. The editor's settle destination dropdown and summary gain the Full text option (en/ru), validation and canonical-policy comparison handle the new value, and the OpenAPI `SettleTo` enum (plus generated client types) gains `full`.
