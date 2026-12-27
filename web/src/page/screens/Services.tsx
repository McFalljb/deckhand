// The core owns the service lifecycle. A log line or description cannot change what may be started or stopped.

import type { ServiceRow, ServiceStatus } from "../../net/protocol.ts";
import { Badge, Card, Empty } from "../../ui/kit.tsx";
import { usePage, useViews } from "../app/context.ts";
import { machineIn, machineName, rowsOf } from "../store/select.ts";
import { useMayEver } from "../use.ts";
import { Read, Run } from "./look.tsx";

const STATUS: Record<ServiceStatus, string> = {
  stopped: "Stopped", waiting: "Waiting", starting: "Starting", running: "Running", unhealthy: "Unhealthy", stopping: "Stopping",
  backoff: "Waiting to restart", away: "Away", failed: "Failed", waiting_for_review: "Review at your Mac",
};
export function Services() {
  const services = useViews((v) => v.services), may = useMayEver(usePage().core, "service.list");
  return <>
    <p class="px-3 text-sm text-muted">Create services and read their logs at your Mac.</p>
    {services ? <List rows={rowsOf(services)} /> : may ? <Read command="service.list" args={{}}>{({ services }) => <List rows={services} />}</Read> : <Empty>Services are not available yet.</Empty>}
  </>;
}
function List({ rows }: { rows: ServiceRow[] }) {
  const views = useViews((v) => v);
  if (!rows.length) return <Empty>No services.</Empty>;
  return <>{rows.map(({ service, hash, name, status, description, note, changed }) => {
    const running = status === "running" || status === "unhealthy";
    const remote = machineIn(service) !== null;
    const machine = remote ? machineName(views, service) : "";
    return <Card key={`${service} ${hash}`}>
      <div class="flex flex-wrap items-center justify-between gap-1"><strong class="break-words text-md">{name}</strong><Badge tone={status === "failed" || status === "unhealthy" ? "danger" : "plain"}>{STATUS[status]}</Badge></div>
      {machine && <p class="break-words text-sm text-muted">{machine}</p>}
      {description && <p class="break-words text-sm text-secondary">{description}</p>}
      {note && <p class="break-words text-md">{note}</p>}
      {changed && <p class="text-sm text-warning">Changes need review at your Mac.</p>}
      {!remote && <div class="flex flex-wrap gap-2">
        {(status === "stopped" || status === "failed") && <Run command="service.start" args={{ service }}>Start</Run>}
        {(running || status === "waiting" || status === "starting" || status === "backoff") && <Run command="service.stop" args={{ service }}>Stop</Run>}
        {running && <Run command="service.restart" args={{ service }}>Restart</Run>}
      </div>}
    </Card>;
  })}</>;
}
