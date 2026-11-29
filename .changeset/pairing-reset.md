---
default: patch
---

# Pairing by code no longer fails with "Connection reset by peer"

A Flick serving its library sometimes refused a pairing code before reading the whole request, which reset the connection before the answer arrived.
