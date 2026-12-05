# Arena intake for Symul

The source repository and its checklist stay separate from this project's record. Passing old CI only verifies the original tree. Each Symul slice must pass its own checks before getting product credit.

| Source handoff | Intake decision | Destination and status |
| --- | --- | --- |
| Arena 5 portable address completion, `4d762555f7a903141ebc7542ef5743eb3674e77d`; supplied SHA-256 `b7b0d748a5b881fcc41cade5be239bee60068fe4863c4fb7542797d09e87d7c6` | Use the behavior proposal. The patch depends on the old omnibox module and calls out its reference TypeScript. Do not apply the patch or import icons, hints, assistant kinds, or the old tracker. | Independent `symul-chrome::address_completion`: literal local-only suffix, known end-of-field typing, UTF-16 selection and guarded acceptance. No native address-bar integration, candidate lookup, network or navigation. |
| Arena 5 assistant/library/new-tab, `c7e3f092529564449772368cce615be8fd02ea12`; supplied SHA-256 `35438f96be43cb392943264d7b165f3ccf2c45a27b4c509fffca70f96c7a5ab4` | Separate review; not a prerequisite for address completion. | Pending selected behavior and dependency review. No legacy profile, old registry, runtime provider tests, assets or tracker imported. |

Native completion remains gated on an actual editor trace establishing an ordinary insertion, known selection and composition status, invalidation when the tab or editor changes, and no navigation on preview or acceptance alone.
