// Browser-test setup: load the real shipped stylesheets (tokens +
// Tailwind theme) once per test file, so layout assertions measure
// the shipped rendering, not unstyled browser defaults. This mirrors
// the hosts' app.css imports; shared components are self-contained
// (no host-defined classes), so the package's own CSS suffices.
import "../src/lib/tokens.css";
import "../src/lib/theme.css";
