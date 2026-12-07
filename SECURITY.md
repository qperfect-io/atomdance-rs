# Security policy

## Supported versions

Security fixes go into the latest minor release only.

## Reporting a vulnerability

Please do not open a public issue. Report it privately through GitHub's
"Report a vulnerability" button on this repository, or by email to
<mimiq.support@qperfect.io>.

Include the affected version, a description, and steps or a file that
reproduces it. We aim to acknowledge reports within 5 working days and to agree
a disclosure date with you once a fix is ready.

## Scope

Of most interest: crashes or memory-safety issues when loading untrusted scene
or schedule files, unsound behaviour across the C FFI, and issues in the web
player when loading remote documents.
