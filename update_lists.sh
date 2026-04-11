#!/bin/bash
set -e

SANCTIONS_DIR="/root/sanctions"
LOG="$SANCTIONS_DIR/update.log"

echo "[$(date -u +%Y-%m-%dT%H:%M:%SZ)] Starting list update" >> "$LOG"

# Download fresh lists
curl -sf -o "$SANCTIONS_DIR/SDN.XML.new" \
  "https://www.treasury.gov/ofac/downloads/sdn.xml" && \
  mv "$SANCTIONS_DIR/SDN.XML.new" "$SANCTIONS_DIR/SDN.XML"

curl -sf -L -o "$SANCTIONS_DIR/UN.xml.new" \
  "https://scsanctions.un.org/resources/xml/en/consolidated.xml" && \
  mv "$SANCTIONS_DIR/UN.xml.new" "$SANCTIONS_DIR/UN.xml"

curl -sf -o "$SANCTIONS_DIR/EU.xml.new" \
  "https://webgate.ec.europa.eu/fsd/fsf/public/files/xmlFullSanctionsList_1_1/content?token=dG9rZW4tMjAxNw" && \
  mv "$SANCTIONS_DIR/EU.xml.new" "$SANCTIONS_DIR/EU.xml"

curl -sf -L -o "$SANCTIONS_DIR/UK.xml.new" \
  "https://sanctionslist.fcdo.gov.uk/docs/UK-Sanctions-List.xml" && \
  mv "$SANCTIONS_DIR/UK.xml.new" "$SANCTIONS_DIR/UK.xml"

# Signal the API to reload
curl -sf -X POST http://localhost:3000/reload >> "$LOG"

echo "[$(date -u +%Y-%m-%dT%H:%M:%SZ)] Update complete" >> "$LOG"
