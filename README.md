# SwiftCheck — Sanctions Screening Engine

Real-time sanctions screening engine written in Rust. Screens names against 31,610 entries across OFAC, UN, EU, and UK sanctions lists in under 10 milliseconds.

## Features

- Sub-10ms per query
- Batch endpoint — 1,000 names per request
- Fragment indexing — catches partial name matches
- Transliteration expansion — 200+ Arabic, Cyrillic, and Korean name variants
- Three-tier output — auto-block, human review, clean pass
- Per-jurisdiction threshold profiles
- Full audit trail in SQLite
- Hot-swap index reload — zero downtime list updates
- Source list attribution per match (OFAC, UN, EU, UK)

## Lists

- OFAC SDN
- UN Consolidated
- EU Financial Sanctions
- UK Sanctions List (FCDO)
- Updated nightly via cron

## API

```bash
curl -X POST https://your-instance/screen \
  -H 'Content-Type: application/json' \
  -d '{"name": "Osama Bin Laden", "profile": "eu"}'
```

## Contact

roosog@gmail.com  
swift-check.netlify.app
