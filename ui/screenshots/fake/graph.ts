/** A small graph of films and actors, for the graph view of the screenshots. */

type Node = {
  id: string
  labels: string[]
  properties: Record<string, unknown>
}

const node = (
  id: string,
  label: string,
  properties: Record<string, unknown>,
): Node => ({
  id: `4:movies:${id}`,
  labels: [label],
  properties,
})

const INCEPTION = node('1', 'Movie', {
  title: 'Inception',
  released: 2010,
  tagline: 'Your mind is the scene of the crime',
})
const THE_REVENANT = node('2', 'Movie', {
  title: 'The Revenant',
  released: 2015,
})
const ACTORS = [
  node('10', 'Person', { name: 'L. DiCaprio', born: 1974 }),
  node('11', 'Person', { name: 'E. Page', born: 1987 }),
  node('12', 'Person', { name: 'T. Hardy', born: 1977 }),
  node('13', 'Person', { name: 'K. Watanabe', born: 1959 }),
]
const DIRECTOR = node('20', 'Person', { name: 'C. Nolan', born: 1970 })

/** The roles of each actor: the actor, the film, and the role. */
const ROLES: [Node, Node, string][] = [
  [ACTORS[0], INCEPTION, 'Cobb'],
  [ACTORS[1], INCEPTION, 'Ariadne'],
  [ACTORS[2], INCEPTION, 'Eames'],
  [ACTORS[3], INCEPTION, 'Saito'],
  [ACTORS[0], THE_REVENANT, 'Hugh Glass'],
  [ACTORS[2], THE_REVENANT, 'John Fitzgerald'],
]

let nextRelationship = 0

function relationship(
  type: string,
  start: Node,
  end: Node,
  properties: Record<string, unknown>,
) {
  nextRelationship += 1
  return {
    id: `5:movies:${nextRelationship}`,
    type,
    start: start.id,
    end: end.id,
    properties,
  }
}

/** The rows of `MATCH (p:Person)-[r]->(m:Movie) RETURN p, r, m`. */
export function graphRows(): (string | null)[][] {
  nextRelationship = 0
  const acted = ROLES.map(([actor, film, role]) => [
    actor,
    relationship('ACTED_IN', actor, film, { roles: [role] }),
    film,
  ])
  const directed = [
    [DIRECTOR, relationship('DIRECTED', DIRECTOR, INCEPTION, {}), INCEPTION],
  ]
  return [...acted, ...directed].map((row) =>
    row.map((value) => JSON.stringify(value)),
  )
}
