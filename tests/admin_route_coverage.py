"""Static route/control inventory, not a substitute for authenticated API/browser tests."""

import re
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]


def admin_routes(source, prefix="/v1/admin/"):
    """Read balanced .route calls, including chained .get/.post method routers."""
    for match in re.finditer(r'\.route\(\s*"(' + re.escape(prefix) + r'[^"]+)"\s*,', source):
        start, depth = match.end(), 1
        quoted = escaped = False
        end = start
        for end in range(start, len(source)):
            char = source[end]
            if quoted:
                if escaped:
                    escaped = False
                elif char == "\\":
                    escaped = True
                elif char == '"':
                    quoted = False
            elif char == '"':
                quoted = True
            elif char == "(":
                depth += 1
            elif char == ")":
                depth -= 1
                if depth == 0:
                    break
        assert depth == 0, f"Unbalanced route: {match.group(1)}"
        for method in re.findall(r"\b(get|post|put|delete|patch|head)\s*\(", source[start:end]):
            yield method.upper(), match.group(1)


# A named usable control per action; the generic request playground never counts.
# Handler checks include loop-bound controls and observability's shared refresh.
INVENTORY = {
    ("GET", "/v1/admin/tokens"): ("console-tools.js", "token-status"),
    ("POST", "/v1/admin/tokens/reload"): ("console-tools.js", "token-reload"),
    ("POST", "/v1/admin/memory/bindings/reload"): ("console-tools.js", "memory-bindings-reload"),
    ("POST", "/v1/admin/memory/bindings/preflight"): ("console-tools.js", "memory-bindings-preflight"),
    ("GET", "/v1/admin/memory/bindings/status"): ("console-tools.js", "memory-bindings-status"),
    ("POST", "/v1/admin/tokens/revoke-read-only"): ("console-tools.js", "token-revoke"),
    ("GET", "/v1/admin/audit"): ("console-tools.js", "read-audit"),
    ("GET", "/v1/admin/audit/persistent"): ("console-tools.js", "persistent-audit"),
    ("GET", "/v1/admin/backups"): ("console-tools.js", "list-backups"),
    ("POST", "/v1/admin/backups"): ("console-tools.js", "create-backup"),
    ("POST", "/v1/admin/restores"): ("console-tools.js", "stage-restore"),
    ("POST", "/v1/admin/restores/select"): ("console-tools.js", "select-restore"),
    ("GET", "/v1/admin/maintenance/auto"): ("console-tools.js", "auto-maintenance-read"),
    ("PUT", "/v1/admin/maintenance/auto"): ("console-tools.js", "auto-maintenance-save"),
    ("POST", "/v1/admin/maintenance/auto/tick"): ("console-tools.js", "auto-maintenance-tick"),
    ("GET", "/v1/admin/backups/schedule"): ("console-tools.js", "backup-schedule-read"),
    ("PUT", "/v1/admin/backups/schedule"): ("console-tools.js", "backup-schedule-save"),
    ("POST", "/v1/admin/backups/schedule/run"): ("console-tools.js", "backup-schedule-run"),
    ("POST", "/v1/admin/backups/{name}/verify"): ("console-tools.js", "backup-verify"),
    ("POST", "/v1/admin/backups/{name}/drill"): ("console-tools.js", "backup-drill"),
    ("GET", "/v1/admin/credentials"): ("console-tools.js", "cred-list"),
    ("POST", "/v1/admin/credentials"): ("console-tools.js", "cred-create"),
    ("POST", "/v1/admin/credentials/{id}/rotate"): ("console-tools.js", "cred-table"),
    ("POST", "/v1/admin/credentials/{id}/revoke"): ("console-tools.js", "cred-table"),
    ("GET", "/v1/admin/webhooks"): ("console-tools.js", "webhook-list"),
    ("POST", "/v1/admin/webhooks"): ("console-tools.js", "webhook-create"),
    ("GET", "/v1/admin/webhooks/{id}"): ("console-tools.js", "webhook-status"),
    ("DELETE", "/v1/admin/webhooks/{id}"): ("console-tools.js", "webhook-delete"),
    ("GET", "/v1/admin/diagnostics/slow-queries"): ("console-tools.js", "slow-queries"),
    ("GET", "/v1/admin/logs"): ("observability.js", "obs-refresh"),
    ("GET", "/v1/admin/metrics/summary"): ("observability.js", "obs-refresh"),
    ("GET", "/v1/admin/tenants"): ("admin-tools.js", "tenant-list"),
    ("POST", "/v1/admin/tenants"): ("admin-tools.js", "tenant-create"),
    ("DELETE", "/v1/admin/tenants/{id}"): ("admin-tools.js", "tenant-delete"),
    ("GET", "/v1/admin/tenants/{id}/usage"): ("admin-tools.js", "tenant-usage"),
    ("PUT", "/v1/admin/tenants/{id}/settings"): ("admin-tools.js", "tenant-save-settings"),
    ("POST", "/v1/admin/tenants/{id}/suspend"): ("admin-tools.js", "tenant-suspend"),
    ("POST", "/v1/admin/tenants/{id}/resume"): ("admin-tools.js", "tenant-resume"),
    ("POST", "/v1/admin/tls/reload"): ("admin-tools.js", "tls-reload"),
    ("GET", "/v1/admin/replication/export"): ("admin-tools.js", "replication-export"),
    ("GET", "/v1/admin/users"): ("admin-tools.js", "user-list"),
    ("POST", "/v1/admin/users"): ("admin-tools.js", "user-create"),
    ("PUT", "/v1/admin/users/{id}"): ("admin-tools.js", "user-save"),
    ("DELETE", "/v1/admin/users/{id}"): ("admin-tools.js", "user-delete"),
    ("POST", "/v1/admin/users/{id}/password"): ("admin-tools.js", "user-reset-password"),
    ("GET", "/v1/admin/compaction"): ("admin-tools.js", "compaction-refresh"),
    ("PUT", "/v1/admin/compaction/config"): ("admin-tools.js", "compaction-save"),
    ("POST", "/v1/admin/compaction/jobs"): ("admin-tools.js", "compaction-start"),
    # The card polls the status and reads a watched job by id once a later run replaces it.
    ("GET", "/v1/admin/compaction/jobs/{id}"): ("admin-tools.js", "compaction-refresh"),
    ("POST", "/v1/admin/compaction/jobs/{id}/cancel"): ("admin-tools.js", "compaction-cancel"),
    # Azure Blob cloud backup card (Administration > Backup & recovery > Cloud backup).
    ("GET", "/v1/admin/cloud-backup"): ("admin-tools.js", "cloud-backup-refresh"),
    ("PUT", "/v1/admin/cloud-backup"): ("admin-tools.js", "cloud-backup-save"),
    ("POST", "/v1/admin/cloud-backup/run"): ("admin-tools.js", "cloud-backup-run"),
    ("POST", "/v1/admin/cloud-backup/collect"): ("admin-tools.js", "cloud-backup-collect"),
    ("GET", "/v1/admin/cloud-backup/sets"): ("admin-tools.js", "cloud-backup-sets"),
    ("POST", "/v1/admin/cloud-backup/sets/{id}/drill"): ("admin-tools.js", "cloud-backup-drill"),
    ("POST", "/v1/admin/cloud-backup/sets/{id}/restore"): ("admin-tools.js", "cloud-backup-restore"),
    ("POST", "/v1/admin/cloud-backup/sets/{id}/pins"): ("admin-tools.js", "cloud-backup-pin"),
    ("DELETE", "/v1/admin/cloud-backup/sets/{id}/pins/{pin}"): ("admin-tools.js", "cloud-backup-unpin"),
    ("GET", "/v1/admin/auto-failover"): ("admin-tools.js", "auto-failover-refresh"),
    ("PUT", "/v1/admin/auto-failover"): ("admin-tools.js", "auto-failover-toggle"),
    # Users > Tenant deployments (design EPIC-011): list recorded operations, record create, readers and
    # retire requests, check one operation and cancel it. Nothing runs in Azure (cloud execution, OD-002).
    ("GET", "/v1/admin/tenant-deployment-operations"): ("admin-tools.js", "tenant-deployment-refresh"),
    ("POST", "/v1/admin/tenant-deployments"): ("admin-tools.js", "tenant-deployment-create"),
    ("POST", "/v1/admin/tenant-deployments/{tenant}/readers"): ("admin-tools.js", "tenant-deployment-readers"),
    ("POST", "/v1/admin/tenant-deployments/{tenant}/retire"): ("admin-tools.js", "tenant-deployment-retire"),
    ("GET", "/v1/admin/tenant-deployment-operations/{operation}"): ("admin-tools.js", "tenant-deployment-check"),
    # The dashboard sends cancel and the DD-002 first-credential delivery actions (tenant-deployment-issue,
    # -acknowledge and -replace; the one-time token is shown only on the page, never stored). Resume, rollback and
    # release stay API/CLI only.
    ("POST", "/v1/admin/tenant-deployment-operations/{operation}/{action}"): ("admin-tools.js", "tenant-deployment-cancel"),
    # Live monitor > Server role and replication panel, refreshed with the other observability reads.
    ("GET", "/v1/admin/serve-status"): ("observability.js", "obs-refresh"),
}

# Admin routes deliberately without a dashboard control. Each needs a reason, and
# the dashboard must not half-implement one.
BACKEND_ONLY = {
    ("POST", "/v1/admin/tenant-deployments/{tenant}/migrations"): (
        "design-tenant-provisioning ITEM-024: tenant migration is excluded from the dashboard (do not use it); "
        "the Tenant deployments panel offers create, readers, retire, cancel and create-stage credential delivery only"
    ),
}

# Graph routes (src/server/graph.rs).
# graph.js builds its own controls inside <section id="graph"> (the Graph workspace), so the control id is
# checked in the script that creates it rather than in index.html.
GRAPH_ONLY = {("GET", "/v1/admin/graph/stats"): ("graph.js", "graph-stats")}


def main():
    graph_source = ROOT / "src" / "server" / "graph.rs"
    sources = [ROOT / "src" / "server.rs", *sorted((ROOT / "src" / "server").glob("*.rs"))]
    sources = [path for path in sources if path != graph_source]
    registered = {route for path in sources for route in admin_routes(path.read_text(encoding="utf-8"))}
    assert not set(INVENTORY) & set(BACKEND_ONLY), "A route cannot have a control and be backend-only"
    classified = set(INVENTORY) | set(BACKEND_ONLY)
    assert registered == classified, (
        f"Admin route inventory drift: missing controls={registered - classified}; "
        f"removed server routes={classified - registered}"
    )
    if graph_source.exists():
        graph_routes = set(admin_routes(graph_source.read_text(encoding="utf-8")))
        assert graph_routes == set(GRAPH_ONLY), f"Graph admin route drift: {graph_routes ^ set(GRAPH_ONLY)}"
    dashboard = ROOT / "src" / "dashboard"
    markup = (dashboard / "index.html").read_text(encoding="utf-8")
    assert '<section id="graph"' in markup and 'src="/dashboard/graph.js"' in markup, "Graph workspace is not wired into index.html"
    for (method, route), (script, control) in GRAPH_ONLY.items():
        source = (dashboard / script).read_text(encoding="utf-8")
        assert f'id: "{control}"' in source, f"{method} {route}: missing UI #{control} in {script}"
        assert f'$("{control}")' in source, f"{method} {route}: missing handler #{control}"
        assert route.split("{", 1)[0] in source, f"{method} {route}: missing request path in {script}"
    scripts = {name: (dashboard / name).read_text(encoding="utf-8") for name, _ in INVENTORY.values()}
    for (method, route), (script, control) in INVENTORY.items():
        assert f'id="{control}"' in markup, f"{method} {route}: missing UI #{control}"
        # Tenant deployment controls are named through TD("...") in admin-tools.js.
        short = control.removeprefix("tenant-deployment-")
        assert f'"{control}"' in scripts[script] or (short != control and f'on(TD("{short}")' in scripts[script]), (
            f"{method} {route}: missing handler #{control}")
        prefix = route.split("{", 1)[0]
        assert prefix in scripts[script], f"{method} {route}: missing request path in {script}"
    every_script = "".join(path.read_text(encoding="utf-8") for path in sorted(dashboard.glob("*.js")))
    inventoried = [route for _, route in INVENTORY]
    for (method, route), reason in BACKEND_ONLY.items():
        assert reason, f"{method} {route}: backend-only routes need a reason"
        # A prefix shared with a route that has a control is allowed; then the route's own tail must be absent.
        prefix = route.split("{", 1)[0]
        probe = route.rsplit("}", 1)[-1] if any(other.startswith(prefix) for other in inventoried) else prefix
        assert probe and probe not in every_script + markup, (
            f"{method} {route}: the dashboard references a backend-only route; inventory its control instead")
    admin = scripts["admin-tools.js"]
    for verb in ["readers", "retire", "cancel"]:
        assert f"}}/{verb}`" in admin, f"Missing tenant deployment {verb} request path"
    actions = set(re.findall(r"tenant-deployment-operations/\$\{[^}]+\}/([a-z-]+)", admin))
    assert actions == {"cancel"}, f"The dashboard may only send the tenant deployment cancel action, found {sorted(actions)}"
    console = scripts["console-tools.js"]
    for control in ["pitr-run", "cred-tenant", "cred-rpm", "cred-max-vectors", "cred-max-vectors-per-collection"]:
        assert f'id="{control}"' in markup and f'"{control}"' in console, f"Missing admin input/control #{control}"
    for verb in ["rotate", "revoke"]:
        assert f'"{verb}"' in console and f"/{verb}`" in console, f"Missing credential {verb} action"
    print(f"PASS static admin route inventory: {len(registered)} method/actions across "
          f"{len({route for _, route in registered})} paths; {len(INVENTORY)} named controls, "
          f"{len(BACKEND_ONLY)} backend-only; not playground")


if __name__ == "__main__":
    main()
