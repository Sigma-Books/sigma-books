import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { chercher, fixerLangue } from '../i18n/index.ts';
import type { ClientApi } from './client.ts';
import { ErreurApi, traduireReponse } from './erreurs.ts';
import { messageMetier } from './messages.ts';
import {
	anonymiserTiers,
	apercevoirFusionTiers,
	archiverTiers,
	creerTiers,
	desarchiverTiers,
	estApercuFusion,
	estAvertissement,
	estComptesBancaires,
	estFicheTiers,
	estPageTiers,
	estResultatAnonymisation,
	estResultatFusion,
	fusionnerTiers,
	listerPageTiers,
	lireComptesBancaires,
	lireFicheTiers,
	modifierComptesBancaires,
	modifierTiers,
	MOTIFS_TIERS,
	parametresListeTiers,
	rechercheTiersValide,
	rompreFusionTiers
} from './tiers.ts';
import type { Uuid } from './types.ts';

// Données d'exemple inventées pour les tests : aucun nom, courriel ni numéro réel.
const C = '0b0f6c43-7c47-4a43-9d1e-2f4f6f0a1b2c' as Uuid;
const D = '1c1f6c43-7c47-4a43-9d1e-2f4f6f0a1b2d' as Uuid;
const T = '2d2f6c43-7c47-4a43-9d1e-2f4f6f0a1b2e' as Uuid;
const T2 = '3e3f6c43-7c47-4a43-9d1e-2f4f6f0a1b2f' as Uuid;

const ENTETE = {
	id: T,
	code: 'T0001',
	nom: 'Société d’exemple',
	type: 'fournisseur',
	compte_collectif: '4011',
	actif: true,
	devise: null,
	assujetti_tva: false,
	soumis_retenue: false,
	condition_reglement: null
};

const FICHE = {
	...ENTETE,
	motif_archivage: null,
	archive_le: null,
	identifiants: [{ id: T2, type: 'TYPE_A', valeur: 'X-1' }],
	adresses: [
		{ id: C, libelle: null, rue: 'Rue 1', code_postal: null, ville: null, region: null, pays: 'SN' }
	],
	contacts: [{ id: D, type: 'courriel', valeur: 'a@b.example', nom: null }],
	avertissements: [{ code: 'identifiant_doublon', type: 'TYPE_A', tiers: [T2] }],
	fusion: null,
	sources_fusion: [],
	anonymisation: []
};

describe('gardes', () => {
	it('une page de tiers est reconnue et normalisée (facultatifs lus null)', () => {
		const sans: Record<string, unknown> = { ...ENTETE };
		delete sans.devise;
		delete sans.condition_reglement;
		const page: unknown = { tiers: [sans], suite: undefined };
		assert.equal(estPageTiers(page), true);
		const lue = page as {
			tiers: { devise: unknown; condition_reglement: unknown }[];
			suite: unknown;
		};
		assert.equal(lue.tiers[0]?.devise, null);
		assert.equal(lue.tiers[0]?.condition_reglement, null);
		assert.equal(lue.suite, null);
		assert.equal(estPageTiers({ tiers: [ENTETE], suite: T }), true);
	});

	it('une page de forme invalide ou hostile est refusée', () => {
		const refuses: unknown[] = [
			null,
			[],
			{ tiers: 'x', suite: null },
			{ tiers: [{ ...ENTETE, id: 'pas-un-uuid' }], suite: null },
			{ tiers: [{ ...ENTETE, actif: 'oui' }], suite: null },
			{ tiers: [{ ...ENTETE, type: '<x>' }], suite: null },
			{ tiers: [{ ...ENTETE, nom: 3 }], suite: null },
			{ tiers: [ENTETE], suite: '../x' },
			{ tiers: [ENTETE], suite: 'a'.repeat(81) }
		];
		for (const v of refuses) assert.equal(estPageTiers(v), false, JSON.stringify(v));
	});

	it('la fiche est reconnue ; un champ futur du serveur ne la casse pas', () => {
		assert.equal(estFicheTiers({ ...FICHE, champ_futur: 1 }), true);
		const sansFacultatifs = {
			...FICHE,
			adresses: [{ id: C }],
			contacts: [{ id: D, type: 'mobile', valeur: 'v' }]
		};
		assert.equal(estFicheTiers(sansFacultatifs), true);
		assert.equal(sansFacultatifs.adresses[0]?.['rue' as never], null);
	});

	it('la fiche refuse une liste mal formée', () => {
		const refuses: unknown[] = [
			{ ...FICHE, identifiants: [{ id: 'x', type: 'A', valeur: 'v' }] },
			{ ...FICHE, identifiants: [{ id: T2, type: '', valeur: 'v' }] },
			{ ...FICHE, adresses: [{ id: C, rue: 3 }] },
			{ ...FICHE, contacts: [{ id: D, type: 'courriel' }] },
			{ ...FICHE, avertissements: [{ code: 'Pas Valide' }] },
			{ ...FICHE, avertissements: [{ code: 'a', tiers: ['x'] }] },
			{ ...FICHE, avertissements: undefined },
			{ ...FICHE, motif_archivage: 4 },
			{ ...FICHE, fusion: undefined },
			{ ...FICHE, fusion: { id: D } },
			{ ...FICHE, fusion: { id: 'x', cible: T2 } },
			{ ...FICHE, sources_fusion: undefined },
			{ ...FICHE, sources_fusion: ['x'] },
			{ ...FICHE, anonymisation: undefined },
			{ ...FICHE, anonymisation: ['tout'] }
		];
		for (const v of refuses) assert.equal(estFicheTiers(v), false, JSON.stringify(v));
	});

	it('la fiche dit la fusion, les sources de fusion et les étapes d’anonymisation faites', () => {
		const fusionnee = {
			...FICHE,
			fusion: { id: D, cible: T2 },
			sources_fusion: [C],
			anonymisation: ['contact', 'complete']
		};
		assert.equal(estFicheTiers(fusionnee), true);
		assert.deepEqual(fusionnee.fusion, { id: D, cible: T2 });
		assert.equal(estFicheTiers({ ...FICHE, anonymisation: ['contact'] }), true);
	});

	it('l’aperçu d’une fusion rend la source, la cible et les avertissements', () => {
		const apercu = {
			id: T,
			cible: T2,
			avertissements: [
				{ code: 'noms_differents' },
				{ code: 'identifiants_differents', type: 'TYPE_A' }
			]
		};
		assert.equal(estApercuFusion(apercu), true);
		assert.equal(estApercuFusion({ ...apercu, avertissements: [] }), true);
		assert.equal(estApercuFusion({ ...apercu, cible: 'x' }), false);
		assert.equal(estApercuFusion({ ...apercu, avertissements: [{ code: 'Pas Valide' }] }), false);
		assert.equal(estApercuFusion({ id: T, cible: T2 }), false);
	});

	it('les avertissements ont une forme sûre', () => {
		assert.equal(estAvertissement({ code: 'noms_differents' }), true);
		assert.equal(estAvertissement({ code: 'compte_bancaire_doublon', ligne: D, tiers: [T] }), true);
		assert.equal(estAvertissement({ code: 'x', ligne: 'pas-un-uuid' }), false);
	});

	it('les coordonnées bancaires, la fusion et l’anonymisation', () => {
		const bancaires = {
			id: T,
			comptes: [{ id: D, type: 'IBAN', numero: 'N-1', etablissement: null, devise: 'XXX' }],
			avertissements: []
		};
		assert.equal(estComptesBancaires(bancaires), true);
		assert.equal(estComptesBancaires({ ...bancaires, comptes: [{ id: D, type: 'IBAN' }] }), false);
		const fusion = {
			id: T,
			cible: T2,
			fusion: D,
			rompue: false,
			source_archivee: true,
			avertissements: [{ code: 'noms_differents' }]
		};
		assert.equal(estResultatFusion(fusion), true);
		assert.equal(estResultatFusion({ ...fusion, rompue: 'non' }), false);
		assert.equal(estResultatAnonymisation({ id: T, etape: 'contact', anonymises: [T] }), true);
		assert.equal(estResultatAnonymisation({ id: T, etape: 'tout', anonymises: [] }), false);
		assert.equal(estResultatAnonymisation({ id: T, etape: 'complete', anonymises: ['x'] }), false);
	});
});

interface Appel {
	methode: string;
	chemin: string;
	corps?: unknown;
}

/** Faux client : consigne chaque appel et rend une réponse fixe (déjà passée à la garde). */
function faux(reponse: unknown): { api: ClientApi; appels: Appel[] } {
	const appels: Appel[] = [];
	const api = {
		lire: async (chemin: string, garde: (v: unknown) => boolean) => {
			appels.push({ methode: 'GET', chemin });
			assert.equal(garde(reponse), true);
			return reponse;
		},
		muter: async (
			methode: string,
			chemin: string,
			garde: (v: unknown) => boolean,
			corps: unknown
		) => {
			appels.push({ methode, chemin, corps });
			assert.equal(garde(reponse), true);
			return reponse;
		}
	} as unknown as ClientApi;
	return { api, appels };
}

describe('appels', () => {
	const base = `/api/cabinets/${C}/dossiers/${D}/tiers`;

	it('la liste forme son adresse, avec un curseur vérifié', async () => {
		const { api, appels } = faux({ tiers: [], suite: null });
		await listerPageTiers(api, C, D);
		await listerPageTiers(api, C, D, T, 50);
		assert.deepEqual(
			appels.map((a) => a.chemin),
			[`${base}?limite=100`, `${base}?limite=50&apres=${T}`]
		);
		for (const apres of ['../x', 'a&b=1', '']) {
			assert.throws(() => listerPageTiers(api, C, D, apres), TypeError, apres);
		}
		for (const limite of [0, 201, 1.5]) {
			assert.throws(() => listerPageTiers(api, C, D, null, limite), TypeError);
		}
	});

	it('la recherche et les filtres de la liste partent au serveur, encodés et bornés', async () => {
		const { api, appels } = faux({ tiers: [], suite: null });
		await listerPageTiers(api, C, D, null, 100, { q: 'Société & Fils 100%', actif: true });
		await listerPageTiers(api, C, D, T, 50, { actif: false, type: 'fournisseur' });
		await listerPageTiers(api, C, D, null, 100, { q: 'é+_' });
		assert.deepEqual(
			appels.map((a) => a.chemin),
			[
				`${base}?limite=100&q=Soci%C3%A9t%C3%A9%20%26%20Fils%20100%25&actif=true`,
				`${base}?limite=50&apres=${T}&actif=false&type=fournisseur`,
				`${base}?limite=100&q=%C3%A9%2B_`
			]
		);
		// Sans filtre : la requête d'avant.
		assert.equal(parametresListeTiers(null, 100), 'limite=100');
		assert.equal(parametresListeTiers(null, 100, {}), 'limite=100');
	});

	it('un filtre hors bornes ne forme jamais d’adresse', () => {
		const { api } = faux({ tiers: [], suite: null });
		for (const filtre of [
			{ q: '' },
			{ q: 'a'.repeat(201) },
			{ q: 'a\u0000b' },
			{ q: 'a\u200Eb' },
			{ type: 'Client' },
			{ type: 'a&actif=true' },
			{ type: '' }
		]) {
			assert.throws(() => listerPageTiers(api, C, D, null, 100, filtre), TypeError);
		}
		// 200 caractères exactement : admis, y compris hors plan de base (compté par point de code).
		assert.equal(rechercheTiersValide('é'.repeat(200)), true);
		assert.equal(rechercheTiersValide('😀'.repeat(200)), true);
		assert.equal(rechercheTiersValide('😀'.repeat(201)), false);
	});

	it('l’aperçu de fusion est une lecture, avec la cible dans la requête', async () => {
		const { api, appels } = faux({ id: T, cible: T2, avertissements: [] });
		const apercu = await apercevoirFusionTiers(api, C, D, T, T2);
		assert.deepEqual(apercu.avertissements, []);
		assert.deepEqual(appels, [
			{ methode: 'GET', chemin: `${base}/${T}/fusion/apercu?cible=${T2}` }
		]);
	});

	it('chaque action vise la bonne route avec le bon corps', async () => {
		const { api, appels } = faux(FICHE);
		await lireFicheTiers(api, C, D, T);
		await creerTiers(api, C, D, {
			nom: 'n',
			type: 'client',
			compte_collectif: '411',
			assujetti_tva: false,
			soumis_retenue: false
		});
		await modifierTiers(api, C, D, T, { nom: 'm', devise: null });
		await archiverTiers(api, C, D, T, 'doublon');
		await desarchiverTiers(api, C, D, T);
		assert.deepEqual(
			appels.map((a) => `${a.methode} ${a.chemin.replace(base, '')}`),
			[
				`GET /${T}`,
				'POST ',
				`POST /${T}/modification`,
				`POST /${T}/archivage`,
				`POST /${T}/desarchivage`
			]
		);
		assert.deepEqual(appels[2]?.corps, { nom: 'm', devise: null });
		assert.deepEqual(appels[3]?.corps, { motif: 'doublon' });
		assert.deepEqual(appels[4]?.corps, {});
	});

	it('coordonnées bancaires, fusion, rupture et anonymisation', async () => {
		const bancaires = faux({ id: T, comptes: [], avertissements: [] });
		await lireComptesBancaires(bancaires.api, C, D, T);
		await modifierComptesBancaires(bancaires.api, C, D, T, [{ type: 'IBAN', numero: 'N' }]);
		assert.deepEqual(bancaires.appels[1], {
			methode: 'POST',
			chemin: `${base}/${T}/comptes-bancaires`,
			corps: { comptes: [{ type: 'IBAN', numero: 'N' }] }
		});
		const fusion = faux({
			id: T,
			cible: T2,
			fusion: D,
			rompue: false,
			source_archivee: true,
			avertissements: []
		});
		await fusionnerTiers(fusion.api, C, D, T, T2, 'doublon');
		await rompreFusionTiers(fusion.api, C, D, T, 'erreur');
		assert.deepEqual(fusion.appels, [
			{ methode: 'POST', chemin: `${base}/${T}/fusion`, corps: { cible: T2, motif: 'doublon' } },
			{ methode: 'POST', chemin: `${base}/${T}/fusion/rupture`, corps: { motif: 'erreur' } }
		]);
		const anonymisation = faux({ id: T, etape: 'complete', anonymises: [T] });
		await anonymiserTiers(anonymisation.api, C, D, T, 'complete');
		assert.deepEqual(anonymisation.appels[0], {
			methode: 'POST',
			chemin: `${base}/${T}/anonymisation`,
			corps: { etape: 'complete' }
		});
	});
});

describe('messages des refus', () => {
	it('chaque motif de tiers, reçu du serveur, est traduit sans rien citer', async () => {
		fixerLangue('fr');
		for (const [motif, statut] of MOTIFS_TIERS) {
			const reponse = new Response(JSON.stringify({ erreur: motif }), {
				status: statut,
				headers: { 'content-type': 'application/json' }
			});
			const erreur = await traduireReponse(reponse);
			assert.ok(erreur instanceof ErreurApi);
			assert.equal(erreur.detail?.motif, motif);
			const message = messageMetier(erreur);
			assert.ok(message !== '' && !message.startsWith('erreur.') && !message.includes('{'), motif);
			assert.ok(chercher(`saisie.motif.${motif}`) !== null, motif);
		}
	});
});

describe('cohérence avec les codes du serveur', () => {
	const ERREUR = new URL('../../../../crates/api/src/serveur/erreur.rs', import.meta.url);

	function codesDe(source: string, impl: string, statut: number): [string, number][] {
		const debut = source.indexOf(`impl ${impl} {`);
		assert.notEqual(debut, -1, impl);
		const fin = source.indexOf('\nimpl ', debut + 1);
		const bloc = source.slice(debut, fin === -1 ? undefined : fin);
		return [...bloc.matchAll(/=>\s*"([a-z0-9_]+)"/g)].map((m): [string, number] => [
			m[1] as string,
			statut
		]);
	}

	// Sans les sources du serveur (dépôt partiel), le contrôle est sauté, comme celui de la CSP.
	it(
		'chaque code de tiers, de fusion et d’anonymisation du serveur est connu, avec son statut',
		{ skip: !existsSync(ERREUR) },
		() => {
			const source = readFileSync(ERREUR, 'utf8');
			const serveur = [
				...codesDe(source, 'MotifConflit', 409),
				...codesDe(source, 'MotifValidation', 422)
			].filter(([code]) => /^(tiers_|fusion_|anonymisation_)/.test(code));
			const connus = new Map<string, number>(MOTIFS_TIERS);
			// `tiers_manquant`, `tiers_inconnu` et `tiers_inactif` sont ceux du brouillard (L2).
			const hors = new Set(['tiers_manquant', 'tiers_inconnu', 'tiers_inactif']);
			const attendus = serveur.filter(([code]) => !hors.has(code));
			assert.ok(attendus.length >= 17, `codes lus : ${attendus.length}`);
			for (const [code, statut] of attendus) {
				assert.equal(connus.get(code), statut, `${code} : absent de l’interface ou mauvais statut`);
			}
			const noms = new Set(serveur.map(([c]) => c));
			for (const [code] of MOTIFS_TIERS) {
				if (code !== 'aucun_changement') assert.ok(noms.has(code), `${code} : inconnu du serveur`);
			}
		}
	);
});
