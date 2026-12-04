---
name: traffic-classification
description: "How network traffic is classified into applications (scored rules in backend-rs/data/app-signatures.json, classifier in backend-rs/src/services/classifier.rs) and how to diagnose and fix misclassifications. Use before changing signatures, the classifier or its benchmarks, or when an app shows up under the wrong name."
---

# Traffic classification

The full guide is shared with the other coding agents in
`.github/instructions/traffic-classification.instructions.md`; **read it now** before changing anything.
It explains the scoring model, where each kind of signature belongs, and how to test a rule.

Key rules:
- Signatures live only in `backend-rs/data/app-signatures.json`; never add classification logic to code.
- Before changing a rule, gather evidence from the API of a running stack:
  `GET /api/v1/traffic/classify?protocol=TCP&port=<port>&ip=<ip>` (winner plus every matching rule with
  score and evidence), `GET /api/v1/traffic/applications?hours=N`,
  `GET /api/v1/traffic/applications/destinations/{appName}?hours=N`.
- Cover the fix with a case in `backend-rs/src/services/classifier_tests.rs` and run
  `backend-rs/build.sh test classifier`; check `backend-rs/build.sh bench` when adding many rules.
