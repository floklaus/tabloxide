import { beforeEach, describe, expect, test } from 'vitest'
import {
  DEFAULT_ENGINES,
  engineLabel,
  engineLanguage,
  serverLabel,
  useEngineStore,
} from '../engines/engineStore'
import { makeProfile } from '../test/fixtures'
import { toDraft, toProfile, withEngine } from './formModel'

beforeEach(() => {
  useEngineStore.setState({ engines: DEFAULT_ENGINES, error: null })
})

describe('the engine Neo4j', () => {
  test('is known before the engine list loads', () => {
    useEngineStore.setState({ engines: [], error: null })

    expect(engineLabel('neo4j')).toBe('Neo4j')
    expect(engineLanguage('neo4j')).toBe('cypher')
  })

  test('is an official connector to download', () => {
    const entry = DEFAULT_ENGINES.find((item) => item.info.engine === 'neo4j')

    expect(entry?.source.type).toBe('available')
    expect(entry?.info.defaultPort).toBe(7687)
    expect(entry?.info.language).toBe('cypher')
  })

  test('shows the version and the edition after its name', () => {
    expect(serverLabel('neo4j', '5.26.0 Community')).toBe(
      'Neo4j 5.26.0 Community',
    )
  })
})

describe('the form of a Neo4j connection', () => {
  test('a change of the engine to Neo4j fills in the default database and the user', () => {
    const draft = withEngine(
      { ...toDraft(makeProfile()), database: '', user: '' },
      'neo4j',
    )

    const result = toProfile(draft)

    expect(draft.port).toBe('7687')
    expect(result.ok && result.profile).toMatchObject({
      engine: 'neo4j',
      port: 7687,
      database: 'neo4j',
      user: 'neo4j',
    })
  })

  test('a database and a user that the user typed stay', () => {
    const draft = withEngine(
      { ...toDraft(makeProfile()), database: 'movies', user: 'reader' },
      'neo4j',
    )

    expect(draft.database).toBe('movies')
    expect(draft.user).toBe('reader')
  })
})
