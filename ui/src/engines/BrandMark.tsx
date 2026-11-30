import {
  siAnthropic,
  siDuckdb,
  siInfluxdb,
  siMongodb,
  siMysql,
  siNeo4j,
  siPostgresql,
} from 'simple-icons'
import type { AiProvider } from '../bindings'
import { Icon } from '../shell/icons'

/**
 * The marks of the database engines and of the AI services. The shapes come from
 * the package `simple-icons` (CC0). Each mark is a trademark of its owner. A mark
 * has the colour of the text, so that it is readable in each theme.
 */
type Mark = { path: string }

const ENGINE_MARKS: Record<string, Mark | undefined> = {
  postgres: siPostgresql,
  duckdb: siDuckdb,
  mongodb: siMongodb,
  influxdb: siInfluxdb,
  neo4j: siNeo4j,
  mysql: siMysql,
}

const AI_MARKS: Record<AiProvider, Mark> = {
  anthropic: siAnthropic,
}

const DEFAULT_SIZE = 16

/** One mark. The text next to it gives the name, thus the mark has no label. */
function BrandMark({ mark, size }: { mark: Mark; size: number }) {
  return (
    <svg
      className="brand-mark"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
    >
      <path d={mark.path} fill="currentColor" />
    </svg>
  )
}

/**
 * The mark of a database engine. An engine without a mark, for example the engine
 * of a connector that the application does not know, shows a database icon.
 */
export function EngineLogo({
  engine,
  size = DEFAULT_SIZE,
}: {
  engine: string
  size?: number
}) {
  const mark = ENGINE_MARKS[engine]
  return mark ? (
    <BrandMark mark={mark} size={size} />
  ) : (
    <Icon name="database" size={size} />
  )
}

/** The mark of an AI service. */
export function AiProviderLogo({
  provider,
  size = DEFAULT_SIZE,
}: {
  provider: AiProvider
  size?: number
}) {
  return <BrandMark mark={AI_MARKS[provider]} size={size} />
}
