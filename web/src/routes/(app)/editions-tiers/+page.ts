// Éditions de tiers d'un dossier
// (`?cabinet=<uuid>&dossier=<uuid>[&edition=balance-agee|grand-livre|balance|releve][&tiers=<uuid>]`).
// L'identifiant du tiers (jamais son nom) peut être lié directement pour son relevé.
import { NATURES_EDITION_TIERS, type NatureEditionTiers } from '#lib/api/editions-tiers.ts';
import {
	listerComptes,
	listerExercices,
	listerJournaux,
	listerTiersBorne
} from '#lib/api/referentiel.ts';
import { tenter } from '#lib/api/resultat.ts';
import { lireUuid } from '#lib/api/types.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = async ({ url }) => {
	const demandee = url.searchParams.get('edition');
	const nature: NatureEditionTiers =
		NATURES_EDITION_TIERS.find((n) => n === demandee) ??
		(url.searchParams.has('tiers') ? 'releve' : 'balance-agee');
	const tiersDemande = lireUuid(url.searchParams.get('tiers'));
	const charge = await chargerDossier(url, async ({ cabinet, dossier }) => {
		// Ces listes ne servent qu'à proposer des choix et à nommer les identifiants : leur absence
		// n'empêche rien (un identifiant inconnu est cité par son début).
		const [exercices, journaux, tiers, comptes] = await Promise.all([
			tenter(() => listerExercices(api, cabinet, dossier)),
			tenter(() => listerJournaux(api, cabinet, dossier)),
			tenter(() => listerTiersBorne(api, cabinet, dossier)),
			tenter(() => listerComptes(api, cabinet, dossier))
		]);
		return {
			exercices: exercices.ok ? exercices.valeur : [],
			journaux: journaux.ok ? journaux.valeur : [],
			tiers: tiers.ok ? tiers.valeur.tiers : [],
			tiersTronque: tiers.ok ? tiers.valeur.tronquee : false,
			comptes: comptes.ok ? comptes.valeur : []
		};
	});
	return { ...charge, nature, tiersDemande };
};
