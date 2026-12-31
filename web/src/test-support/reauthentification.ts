// Substitut de `reauthentification.svelte.ts` pour les tests de rendu : l'action s'exécute
// directement (la boîte de ré-authentification n'existe pas côté serveur). Réservé aux tests.

import type { IssueSensible } from '../lib/fraicheur.ts';

export async function executerSensible<T>(travail: () => Promise<T>): Promise<IssueSensible<T>> {
	return { fait: true, valeur: await travail() };
}
