# Security policy

## Reporting a vulnerability

Please report vulnerabilities **privately**, through **GitHub Private Vulnerability Reporting**
(GitHub Security Advisories). Do not open a public issue, pull request or discussion for them.

Open the repository's **Security** tab and choose **Report a vulnerability**, or go to
`https://github.com/ZeroAetherion/sovereign-browser/security/advisories/new`. Only you and the
maintainers can see the report, and the fix can be prepared in a private fork linked to the
advisory.

Please include the affected commit or release tag, the component (`shell/`, `port/`, a patch in
`patches/`, a `sovereign:` page), the impact as you understand it, and steps or a page to reproduce
it. We will acknowledge your report, keep you informed while we work on a fix, and credit you in
the advisory unless you prefer to stay anonymous. Please give us a reasonable time to release a fix
before disclosing publicly.

Vulnerabilities in Servo or SpiderMonkey themselves should also go to their upstream projects. If
you are not sure where a bug lives, report it here and we will route it.

### Supported versions

Sovereign Browser is pre-1.0 software. Fixes go to the `main` branch and the latest release tag
(currently `v0.2.0`). Older tags are not maintained.

## What counts as a vulnerability

Web content is untrusted. Examples of what we want to hear about:

- a page that makes the browser do more than a web page may, such as reading local files or
  reaching the Aetherion bus;
- a way for anyone other than `/bin/sovereign-ai` to get answers from `app.ai.browser.*`, or for
  page text to be treated as instructions rather than untrusted data;
- a way to open an address without the person's approval at the Tier 2 gate;
- a sign-in redirect that is loaded, leaked or handed to the wrong caller;
- requests that bypass the ad and tracker filter or `gabriel-net-angel`;
- TLS problems: certificate validation bypasses, downgrade below TLS 1.3;
- memory unsafety reachable from web content (WebAssembly is currently off).

## Known limits

- **Not audited.** Neither the browser nor its patches to Servo have had an independent security
  audit.
- **Single process.** Servo runs in one process with the shell; there is no per-site process
  isolation yet.
- **Software rendering only.** SWGL renders on the CPU; GPU isolation does not apply.
