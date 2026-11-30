import { findEngine } from '../../engines/engineStore'
import type { ConnectionProfile } from '../../connections/formModel'

/**
 * `true` if the engine of the connection `connectionId` can change rows in the
 * grid. A profile without the engine field is a PostgreSQL connection.
 */
export function canEditRows(
  connections: readonly ConnectionProfile[],
  connectionId: string | undefined,
): boolean {
  const connection = connections.find((item) => item.id === connectionId)
  if (!connection) return false
  const engine = connection.engine ?? 'postgres'
  return findEngine(engine)?.info.capabilities.rowEdit === true
}
