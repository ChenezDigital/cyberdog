# Security policy

## Supported versions

Only the latest release receives security fixes.

## Reporting a vulnerability

Please report vulnerabilities privately through [GitHub private vulnerability reporting](https://github.com/ChenezDigital/cyberdog/security/advisories/new) rather than in a public issue, or email [dev@chenez.com](mailto:dev@chenez.com). Include the affected version, your platform and steps to reproduce. You should receive a reply within a week.

## Verifying releases

Every release archive has a `.sha256` checksum and a signed build-provenance attestation, and is scanned for malware before it is published. Cyberdog's built-in updater checks the checksum and the new program's version before it replaces the running copy. To check an attestation yourself:

```bash
gh attestation verify cyberdog-x86_64-unknown-linux-gnu.tar.gz --repo ChenezDigital/cyberdog
```
