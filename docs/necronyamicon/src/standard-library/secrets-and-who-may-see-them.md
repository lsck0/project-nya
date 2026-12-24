# Secrets and who may see them

> **Waits for P11.** Cryptography and sealed files come with P8. This page is the plan of the chapter.

A secret has a tag that keeps it out of logs, crash reports and files. Who may do what is one question with one answer
in one place.

## What you build

`scry` gets accounts. Some folders are private, and the search box must not admit that they exist.

## Sections

1. Tag a field as secret, and try to print it.
2. Hash a password, seal a file and check a signature.
3. Give accounts a session that can be taken away.
4. Decide who may see a folder with roles.
5. Follow what was done to an account, and by whom.

## Rests on

- R-208, R-403, R-434, R-435
- `LANGUAGE_SPEC.md`, Libraries for services, data and interfaces
- `LANGUAGE_SPEC.md`, Logging and metrics
- `LANGUAGE_SPEC.md`, Debug information, traces and crash reports
- `LANGUAGE_SPEC.md`, Targets and linking
