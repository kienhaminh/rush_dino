"""Narrow Seatbelt profile construction for the disposable S01 validation fixture."""

from pathlib import Path


def quote(path):
    return '"' + str(path).replace("\\", "\\\\").replace('"', '\\"') + '"'


def profile_text(*, app, project, protected_roots, tool_roots, granted_port=None):
    policy_roots = [Path(app), Path(project), *(Path(path) for path in tool_roots)]
    policy_roots = sorted({str(path) for path in policy_roots})
    rules = [
        "(version 1)",
        "(deny default)",
        "(allow process-fork)",
        "(allow process-exec*)",
        "(allow sysctl-read)",
        '(allow file-read-data (literal "/"))',
        "(allow signal (target self))",
    ]
    protected = sorted({str(Path(root).resolve()) for root in protected_roots})
    exclusions = " ".join(f"(require-not (subpath {quote(path)}))" for path in protected)
    ancestors = {str(parent) for root in protected for parent in Path(root).parents
                 if parent == Path(project) or Path(project) in parent.parents}
    mutation_exclusions = " ".join(
        f"(require-not (literal {quote(path)}))" for path in sorted(ancestors))
    metadata = set()
    for root in policy_roots:
        metadata.update(str(parent) for parent in Path(root).parents)
    for path in sorted(metadata):
        rules.append(f"(allow file-read-metadata (literal {quote(path)}))")
    for root in policy_roots:
        scope = f"(require-all (subpath {quote(root)}) {exclusions})"
        rules.append(f"(allow file-read* {scope})")
        rules.append(f"(allow file-map-executable {scope})")
    rules.append(f"(allow file-write* (require-all (subpath {quote(Path(project).resolve())}) "
                 f"{exclusions} {mutation_exclusions}))")
    rules.append('(allow file-write-data (literal "/dev/null"))')
    if granted_port is not None:
        rules.append(f'(allow network-outbound (remote ip "localhost:{int(granted_port)}"))')
    return "\n".join(rules) + "\n"


def validate_grant(grant):
    if grant.get("kind") != "loopback-port" or set(grant) != {"kind", "port"}:
        return False, "unsupported endpoint form; no fallback added"
    port = grant["port"]
    if type(port) is not int or not 1 <= port <= 65535:
        return False, "invalid loopback port"
    return True, "supported loopback-port allowance; no per-address guarantee"
