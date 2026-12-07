// Relevés d'un dossier (`?cabinet=<uuid>&dossier=<uuid>[&compte=<uuid>][&import=<uuid>]`) : dépôt d'un CSV,
// analyse (aperçu) et import avec un profil, imports et lignes, profils d'import, règles de suggestion
// et compte d'attente, propositions de brouillon. Le serveur décide ; rien du fichier n'est gardé dans le
// navigateur.
import {
	lireComptesPrelevement,
	lireReconnaissance,
	listerParametrages,
	listerPropositionsPrelevement
} from '#lib/api/prelevements.ts';
import { listerComptes, listerTiers } from '#lib/api/referentiel.ts';
import {
	lireCompteAttente,
	lireImport,
	listerDepots,
	listerImports,
	listerLignesReleve,
	listerProfils,
	listerRegles
} from '#lib/api/releves.ts';
import { tenter } from '#lib/api/resultat.ts';
import { listerComptesTresorerie } from '#lib/api/tresorerie.ts';
import { lireUuid } from '#lib/api/types.ts';
import { api } from '#lib/application.ts';
import { chargerDossier } from '#lib/contexte-dossier.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) => {
	const compte = lireUuid(url.searchParams.get('compte'));
	const choisi = lireUuid(url.searchParams.get('import'));
	return chargerDossier(url, async ({ cabinet, dossier }) => {
		const [
			comptes,
			profils,
			depots,
			imports,
			regles,
			plan,
			tiers,
			compteAttente,
			comptesPrelevement,
			parametrages
		] = await Promise.all([
			listerComptesTresorerie(api, cabinet, dossier),
			listerProfils(api, cabinet, dossier),
			listerDepots(api, cabinet, dossier),
			listerImports(api, cabinet, dossier),
			listerRegles(api, cabinet, dossier),
			listerComptes(api, cabinet, dossier),
			listerTiers(api, cabinet, dossier),
			tenter(() => lireCompteAttente(api, cabinet, dossier)),
			tenter(() => lireComptesPrelevement(api, cabinet, dossier)),
			tenter(() => listerParametrages(api, cabinet, dossier))
		]);
		// Une erreur de lecture (import absent) s'affiche sous la liste des imports.
		const detail =
			choisi === null
				? null
				: await tenter(async () => {
						const importe = await lireImport(api, cabinet, dossier, choisi);
						const page = await listerLignesReleve(api, cabinet, dossier, choisi);
						return { importe, page };
					});
		// Prélèvements de l'import choisi : reconnaissance (aperçu) et propositions déjà faites.
		const prelevements =
			choisi === null
				? null
				: await tenter(async () => {
						const [reconnaissance, propositions] = await Promise.all([
							lireReconnaissance(api, cabinet, dossier, choisi),
							listerPropositionsPrelevement(api, cabinet, dossier, choisi)
						]);
						return { reconnaissance, propositions };
					});
		return {
			comptesPrelevement,
			parametrages,
			prelevements,
			comptes,
			profils: profils.profils,
			profilsSuivant: profils.suivant,
			depots,
			imports: imports.imports,
			importsSuivant: imports.suivant,
			regles: regles.regles,
			reglesSuivant: regles.suivant,
			plan,
			tiers,
			compteAttente,
			compte,
			choisi,
			detail
		};
	});
};
