// Mouvements à justifier d'un dossier
// (`?cabinet=<uuid>&dossier=<uuid>[&exercice=<uuid>][&periode=<uuid>][&etat=<code>][&devise=<XXX>]`).
import { lireTableau } from '#lib/api/mouvements-justifier.ts';
import { listerExercices } from '#lib/api/referentiel.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import { filtresDepuisAdresse } from '#lib/mouvements-justifier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ url }) => {
	const filtres = filtresDepuisAdresse(url.searchParams);
	const charge = await chargerDossier(url, async ({ cabinet, dossier }) => {
		const [exercices, tableau] = await Promise.all([
			listerExercices(api, cabinet, dossier),
			lireTableau(api, cabinet, dossier, filtres)
		]);
		return { exercices, tableau };
	});
	return { ...charge, filtres };
};
