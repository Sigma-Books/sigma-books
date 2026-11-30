import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { beforeEach, describe, it } from 'node:test';
import { ErreurApi, traduireReponse } from './api/erreurs.ts';
import type { PackPays } from './api/pays.ts';
import type { Compte } from './api/referentiel.ts';
import type { Resultat } from './api/resultat.ts';
import { type ComptesBancairesTiers, type EnteteTiers, type FicheTiers } from './api/tiers.ts';
import type { Uuid } from './api/types.ts';
import { fixerLangue } from './i18n/index.ts';
import {
	actionPossiblementFaite,
	adresseVide,
	bancairesChanges,
	candidatsFusion,
	compteAdmetType,
	compteVide,
	comptesChanges,
	comptesCollectifs,
	confirmationAnonymisationValide,
	contactVide,
	corpsComptes,
	corpsCreation,
	corpsModification,
	diagnostiquerComptes,
	diagnostiquerFiche,
	diagnostiquerMotif,
	etapesRestantes,
	filtreServeur,
	FILTRE_PAR_DEFAUT,
	formulaireDepuis,
	formulaireModifie,
	formulaireVide,
	libelleStatutTiers,
	libelleTypeIdentifiant,
	libelleTypeTiers,
	lignesComptes,
	messageAvertissement,
	messageProbleme,
	messageTiers,
	rechercheAdmissible,
	suiteRelecture,
	typesIdentifiantsBancaires,
	typesIdentifiantsLegaux,
	typesProposes,
	typesTiersAdmis
} from './tiers.ts';

// Données d'exemple inventées : aucun nom, courriel ni numéro réel, aucun pays réel.
const U = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}` as Uuid;

function entete(n: number, surcharge: Partial<EnteteTiers> = {}): EnteteTiers {
	return {
		id: U(n),
		code: `T${n}`,
		nom: `Tiers ${n}`,
		type: 'client',
		compte_collectif: '4111',
		actif: true,
		devise: null,
		assujetti_tva: false,
		soumis_retenue: false,
		condition_reglement: null,
		...surcharge
	};
}

const FICHE: FicheTiers = {
	...entete(1, { devise: 'XXX' }),
	motif_archivage: null,
	archive_le: null,
	identifiants: [{ id: U(10), type: 'TYPE_A', valeur: 'A-1' }],
	adresses: [
		{
			id: U(11),
			libelle: null,
			rue: 'Rue 1',
			code_postal: null,
			ville: 'Ville',
			region: null,
			pays: 'SN'
		}
	],
	contacts: [{ id: U(12), type: 'courriel', valeur: 'a@b.example', nom: null }],
	avertissements: [],
	fusion: null,
	sources_fusion: [],
	anonymisation: []
};

const PACK: PackPays = {
	pays: [
		{
			code: 'XX',
			nom: 'Pays X',
			devise: 'XXX',
			fuseau: 'UTC',
			langue: 'fr',
			identifiants: [
				{ code: 'TYPE_A', libelle: 'Type A' },
				{ code: 'AUTRE', libelle: 'Autre' }
			]
		}
	],
	devises: [],
	fuseaux: [],
	identifiants_bancaires: [{ code: 'IBAN', libelle: 'Numéro IBAN' }]
};

beforeEach(() => fixerLangue('fr'));

describe('liste : recherche et filtres du serveur', () => {
	it('par défaut, seuls les tiers actifs sont demandés, sans recherche ni type', () => {
		assert.deepEqual(filtreServeur(FILTRE_PAR_DEFAUT), { actif: true });
	});

	it('la recherche est rognée et transmise telle quelle, vide : absente', () => {
		const tous = { ...FILTRE_PAR_DEFAUT, statut: 'tous' as const };
		assert.deepEqual(filtreServeur({ ...tous, recherche: '  Société Éclair ' }), {
			q: 'Société Éclair'
		});
		assert.deepEqual(filtreServeur({ ...tous, recherche: '   ' }), {});
	});

	it('les filtres de statut et de type se combinent', () => {
		assert.deepEqual(filtreServeur({ recherche: '', statut: 'archives', type: '' }), {
			actif: false
		});
		assert.deepEqual(filtreServeur({ recherche: 'x', statut: 'tous', type: 'fournisseur' }), {
			q: 'x',
			type: 'fournisseur'
		});
		assert.deepEqual(filtreServeur({ recherche: '', statut: 'actifs', type: 'client' }), {
			actif: true,
			type: 'client'
		});
	});

	it('la recherche admissible reprend les bornes du serveur (confort)', () => {
		assert.equal(rechercheAdmissible(''), true);
		assert.equal(rechercheAdmissible('  '), true);
		assert.equal(rechercheAdmissible('a'.repeat(200)), true);
		assert.equal(rechercheAdmissible('a'.repeat(201)), false);
		assert.equal(rechercheAdmissible('a\u0007b'), false);
		assert.equal(rechercheAdmissible('a\u200Fb'), false);
		assert.equal(rechercheAdmissible('Zoé % _ \\'), true);
	});

	it('les cibles de fusion proposées : autres que la source, tous types et comptes', () => {
		const source = entete(1);
		const lus = [
			source,
			entete(2),
			entete(3, { type: 'fournisseur' }),
			entete(4, { compte_collectif: '4112' })
		];
		assert.deepEqual(
			candidatsFusion(lus, source).map((t) => t.id),
			[U(2), U(3), U(4)]
		);
	});

	const compte = (numero: string, c: Partial<Compte>): Compte => ({
		id: U(Number(numero)),
		numero,
		intitule: `Compte ${numero}`,
		actif: true,
		mouvement: true,
		lettrable: false,
		types_tiers: [],
		...c
	});
	const plan = [
		compte('4012', { collectif: true, types_tiers: ['fournisseur', 'associe'] }),
		compte('4011', { collectif: true, types_tiers: ['client'] }),
		compte('4013', { collectif: true, actif: false, types_tiers: ['salarie'] }),
		compte('6011', { collectif: false }),
		compte('7011', {})
	];

	it('les comptes collectifs proposés viennent de l’API, triés par numéro', () => {
		assert.deepEqual(
			comptesCollectifs(plan).map((c) => c.numero),
			['4011', '4012']
		);
	});

	it('un type choisi restreint les comptes à ceux qui l’admettent', () => {
		assert.deepEqual(
			comptesCollectifs(plan, 'client').map((c) => c.numero),
			['4011']
		);
		assert.deepEqual(
			comptesCollectifs(plan, 'associe').map((c) => c.numero),
			['4012']
		);
		assert.deepEqual(comptesCollectifs(plan, 'salarie'), []);
	});

	it('les types proposés sont ceux des comptes collectifs actifs, jamais une liste en dur', () => {
		assert.deepEqual(typesTiersAdmis(plan), ['associe', 'client', 'fournisseur']);
		assert.deepEqual(typesTiersAdmis([]), []);
		// Un type inconnu du catalogue (autre pays, autre plan) est proposé tel quel.
		assert.deepEqual(
			typesTiersAdmis([compte('1', { collectif: true, types_tiers: ['zz_type'] })]),
			['zz_type']
		);
	});

	it('un compte inconnu ou aucun type : le serveur décide seul', () => {
		assert.equal(compteAdmetType(plan, '4011', 'client'), true);
		assert.equal(compteAdmetType(plan, '4011', 'fournisseur'), false);
		assert.equal(compteAdmetType(plan, '4011', ''), true);
		assert.equal(compteAdmetType(plan, '9999', 'client'), true);
	});
});

describe('types d’identifiants de l’API', () => {
	it('les types légaux viennent du pack du pays du dossier, jamais d’une liste en dur', () => {
		assert.deepEqual(
			typesIdentifiantsLegaux(PACK, 'XX')?.map((t) => t.code),
			['TYPE_A', 'AUTRE']
		);
		assert.equal(typesIdentifiantsLegaux(PACK, 'YY'), null);
		assert.equal(typesIdentifiantsLegaux(null, 'XX'), null);
		assert.deepEqual(
			typesIdentifiantsBancaires(PACK)?.map((t) => t.code),
			['IBAN']
		);
		assert.deepEqual(typesIdentifiantsBancaires({ ...PACK, identifiants_bancaires: [] }), []);
		assert.equal(typesIdentifiantsBancaires(null), null);
	});

	it('le type déjà porté reste proposé, même inconnu de l’API', () => {
		const connus = typesIdentifiantsLegaux(PACK, 'XX');
		assert.deepEqual(
			typesProposes(connus, 'TYPE_A').map((t) => t.code),
			['TYPE_A', 'AUTRE']
		);
		assert.deepEqual(
			typesProposes(connus, 'ANCIEN').map((t) => t.code),
			['TYPE_A', 'AUTRE', 'ANCIEN']
		);
		assert.deepEqual(typesProposes(null, 'ANCIEN'), [{ code: 'ANCIEN', libelle: 'ANCIEN' }]);
		assert.deepEqual(typesProposes(null, ''), []);
		assert.equal(libelleTypeIdentifiant('TYPE_A', connus), 'Type A');
		assert.equal(libelleTypeIdentifiant('INCONNU', connus), 'INCONNU');
		assert.equal(libelleTypeIdentifiant('X', null), 'X');
	});

	it('les libellés des types et statuts', () => {
		assert.equal(libelleTypeTiers('fournisseur'), 'Fournisseur');
		assert.equal(libelleTypeTiers('nouveau_type'), 'nouveau_type');
		assert.equal(libelleStatutTiers(false), 'Archivé');
	});
});

describe('formulaire de la fiche', () => {
	const valide = () => ({
		...formulaireVide(),
		nom: ' Société ',
		type: 'client',
		compteCollectif: '4111'
	});

	it('un formulaire complet de création n’a aucun problème', () => {
		assert.deepEqual(diagnostiquerFiche(valide(), true), []);
	});

	it('les champs obligatoires et les formes sont contrôlés (confort : le serveur décide)', () => {
		const champs = (f: Parameters<typeof diagnostiquerFiche>[0], creation = true) =>
			diagnostiquerFiche(f, creation).map((p) => `${p.champ}:${p.code}`);
		assert.deepEqual(champs(formulaireVide()), [
			'nom:obligatoire',
			'type:obligatoire',
			'compte:obligatoire'
		]);
		assert.deepEqual(champs({ ...valide(), code: 'abc' }), ['code:forme_code']);
		assert.deepEqual(champs({ ...valide(), code: 'abc' }, false), []);
		assert.deepEqual(champs({ ...valide(), code: 'A'.repeat(21) }), ['code:forme_code']);
		assert.deepEqual(champs({ ...valide(), code: 'A-1.b_2'.toUpperCase() }), []);
		assert.deepEqual(champs({ ...valide(), devise: 'xx' }), ['devise:forme_devise']);
		assert.deepEqual(champs({ ...valide(), devise: 'xxx' }), []);
		assert.deepEqual(champs({ ...valide(), nom: 'x'.repeat(201) }), ['nom:trop_long']);
	});

	it('les listes sont contrôlées ligne par ligne', () => {
		const f = {
			...valide(),
			identifiants: [
				{ type: 'A', valeur: '' },
				{ type: 'A', valeur: 'v' },
				{ type: '', valeur: 'v' }
			],
			adresses: [adresseVide(), { ...adresseVide(), rue: 'r', pays: 'sen' }],
			contacts: [{ ...contactVide(), valeur: ' ' }]
		};
		assert.deepEqual(
			diagnostiquerFiche(f, false).map((p) => `${p.champ}:${p.code}`),
			[
				'identifiants:0:valeur:obligatoire',
				'identifiants:1:type:type_en_double',
				'identifiants:2:type:obligatoire',
				'adresses:0:ligne_vide',
				'adresses:1:pays:forme_pays',
				'contacts:0:valeur:obligatoire'
			]
		);
		assert.match(messageProbleme({ code: 'trop_long', max: 200 }), /200/);
		for (const code of ['obligatoire', 'forme_code', 'type_en_double', 'ligne_vide'] as const) {
			assert.ok(!messageProbleme({ code }).startsWith('tiers.'), code);
		}
	});

	it('le corps de création retire les blancs, met la devise en majuscules et omet le vide', () => {
		assert.deepEqual(corpsCreation(valide()), {
			nom: 'Société',
			type: 'client',
			compte_collectif: '4111',
			assujetti_tva: false,
			soumis_retenue: false
		});
		assert.deepEqual(
			corpsCreation({ ...valide(), code: ' C-1 ', devise: 'xxx', assujettiTva: true }),
			{
				nom: 'Société',
				type: 'client',
				compte_collectif: '4111',
				code: 'C-1',
				devise: 'XXX',
				assujetti_tva: true,
				soumis_retenue: false
			}
		);
	});
});

describe('corps de la modification', () => {
	const avant = formulaireDepuis(FICHE);

	it('rien n’a changé : aucune requête', () => {
		assert.equal(corpsModification(avant, formulaireDepuis(FICHE)), null);
		// Des blancs autour d'une valeur ne sont pas un changement.
		const apres = formulaireDepuis(FICHE);
		apres.nom = ` ${apres.nom} `;
		assert.equal(corpsModification(avant, apres), null);
	});

	it('seuls les champs changés partent', () => {
		const apres = formulaireDepuis(FICHE);
		apres.nom = 'Nouveau nom';
		apres.type = 'fournisseur';
		apres.compteCollectif = '4011';
		apres.soumisRetenue = true;
		assert.deepEqual(corpsModification(avant, apres), {
			nom: 'Nouveau nom',
			type: 'fournisseur',
			compte_collectif: '4011',
			soumis_retenue: true
		});
	});

	it('la devise vidée part en null, une devise saisie en majuscules', () => {
		const efface = formulaireDepuis(FICHE);
		efface.devise = '';
		assert.deepEqual(corpsModification(avant, efface), { devise: null });
		const change = formulaireDepuis(FICHE);
		change.devise = 'yyy';
		assert.deepEqual(corpsModification(avant, change), { devise: 'YYY' });
	});

	it('une liste changée part entière, avec les identifiants des lignes conservées', () => {
		const apres = formulaireDepuis(FICHE);
		apres.identifiants[0]!.valeur = ' A-2 ';
		apres.identifiants.push({ type: 'AUTRE', valeur: 'B' });
		apres.adresses[0]!.ville = '';
		apres.adresses.push({ ...adresseVide(), rue: 'Rue 2', pays: 'sn' });
		apres.contacts = [];
		assert.deepEqual(corpsModification(avant, apres), {
			identifiants: [
				{ type: 'TYPE_A', valeur: 'A-2' },
				{ type: 'AUTRE', valeur: 'B' }
			],
			adresses: [
				{ id: U(11), rue: 'Rue 1', pays: 'SN' },
				{ rue: 'Rue 2', pays: 'SN' }
			],
			contacts: []
		});
	});

	it('une liste inchangée n’est pas envoyée', () => {
		const apres = formulaireDepuis(FICHE);
		apres.nom = 'Autre';
		const corps = corpsModification(avant, apres);
		assert.deepEqual(Object.keys(corps ?? {}), ['nom']);
	});

	it('le corps ne contient jamais de champ inconnu du serveur', () => {
		const apres = formulaireDepuis(FICHE);
		apres.contacts.push({ ...contactVide(), valeur: 'v', nom: 'n' });
		const corps = corpsModification(avant, apres);
		assert.deepEqual(corps?.contacts?.[1], { type: 'telephone', valeur: 'v', nom: 'n' });
	});
});

describe('coordonnées bancaires', () => {
	const lues = lignesComptes([
		{ id: U(20), type: 'IBAN', numero: 'N-1', etablissement: null, devise: null }
	]);

	it('le corps garde l’identifiant des lignes existantes et omet le vide', () => {
		assert.deepEqual(corpsComptes(lues), [{ id: U(20), type: 'IBAN', numero: 'N-1' }]);
		assert.deepEqual(
			corpsComptes([{ type: 'RIB', numero: ' N-2 ', etablissement: ' B ', devise: 'xxx' }]),
			[{ type: 'RIB', numero: 'N-2', etablissement: 'B', devise: 'XXX' }]
		);
	});

	it('un changement est détecté ; une liste identique ne part pas', () => {
		assert.equal(
			comptesChanges(
				lues,
				lignesComptes([
					{ id: U(20), type: 'IBAN', numero: 'N-1', etablissement: null, devise: null }
				])
			),
			false
		);
		assert.equal(comptesChanges(lues, [{ ...lues[0]!, numero: 'N-3' }]), true);
		assert.equal(comptesChanges(lues, []), true);
		assert.equal(
			comptesChanges(lues, [...lues, { ...compteVide(), type: 'RIB', numero: 'x' }]),
			true
		);
	});

	it('les contrôles de forme', () => {
		assert.deepEqual(
			diagnostiquerComptes([
				compteVide(),
				{ ...compteVide(), type: 'IBAN', numero: 'n', devise: 'x' }
			]).map((p) => `${p.champ}:${p.code}`),
			[
				'comptes:0:type:obligatoire',
				'comptes:0:numero:obligatoire',
				'comptes:1:devise:forme_devise'
			]
		);
		assert.equal(diagnostiquerComptes(lues).length, 0);
	});
});

describe('motifs et confirmation', () => {
	it('le motif est obligatoire et borné', () => {
		assert.equal(diagnostiquerMotif('  ')?.code, 'obligatoire');
		assert.equal(diagnostiquerMotif('x'.repeat(201))?.code, 'trop_long');
		assert.equal(diagnostiquerMotif('doublon saisi deux fois'), null);
	});

	it('la confirmation de l’anonymisation exige la case, et le code pour l’étape complète', () => {
		const base = { etape: 'contact' as const, comprend: false, saisieCode: '', code: 'T1' };
		assert.equal(confirmationAnonymisationValide(base), false);
		assert.equal(confirmationAnonymisationValide({ ...base, comprend: true }), true);
		const complete = { ...base, etape: 'complete' as const, comprend: true };
		assert.equal(confirmationAnonymisationValide(complete), false);
		assert.equal(confirmationAnonymisationValide({ ...complete, saisieCode: 't1' }), false);
		assert.equal(confirmationAnonymisationValide({ ...complete, saisieCode: ' T1 ' }), true);
		assert.equal(
			confirmationAnonymisationValide({ ...complete, comprend: false, saisieCode: 'T1' }),
			false
		);
	});
});

describe('messages', () => {
	async function erreur(statut: number, corps: unknown): Promise<ErreurApi> {
		return traduireReponse(
			new Response(JSON.stringify(corps), {
				status: statut,
				headers: { 'content-type': 'application/json' }
			})
		);
	}

	it('un 403 et un 404 ont leur texte, quel que soit le contexte', async () => {
		for (const contexte of ['fiche', 'fusion', 'anonymisation'] as const) {
			assert.match(
				messageTiers(await erreur(403, { erreur: 'interdit' }), contexte),
				/ré-authentification/
			);
			assert.match(
				messageTiers(await erreur(404, { erreur: 'introuvable' }), contexte),
				/introuvable/
			);
		}
	});

	it('le motif du serveur est traduit sans rien citer de la requête', async () => {
		const e = await erreur(409, { erreur: 'tiers_brouillon_en_cours' });
		assert.match(messageTiers(e, 'anonymisation'), /brouillon/);
		const solde = await erreur(409, { erreur: 'tiers_solde_non_nul' });
		assert.match(messageTiers(solde, 'anonymisation'), /solde/);
		const delai = await erreur(409, { erreur: 'anonymisation_delai_non_ecoule' });
		assert.match(messageTiers(delai, 'anonymisation'), /conservation/);
		const archive = await erreur(409, { erreur: 'tiers_non_archive' });
		assert.match(messageTiers(archive, 'anonymisation'), /archiv/);
		const code = await erreur(409, { erreur: 'tiers_code_deja_utilise' });
		assert.match(messageTiers(code, 'fiche'), /déjà utilisé/);
	});

	it('« aucun changement » est expliqué selon l’action', async () => {
		const e = await erreur(409, { erreur: 'aucun_changement' });
		assert.match(messageTiers(e, 'rupture'), /aucune fusion/);
		assert.match(messageTiers(e, 'anonymisation'), /déjà faite/);
		assert.match(messageTiers(e, 'archivage'), /déjà dans l’état/);
		assert.match(messageTiers(e, 'fiche'), /Rien n’a changé/);
	});

	it('un 400 de la fiche mentionne le classement, sans deviner la règle', async () => {
		const e = await erreur(400, { erreur: 'requete_invalide' });
		assert.match(messageTiers(e, 'fiche'), /compte collectif/);
		assert.match(messageTiers(e, 'comptes'), /coordonnées bancaires/);
		assert.equal(messageTiers(e, 'liste'), 'La demande est invalide.');
	});

	it('une erreur réseau garde son message général', () => {
		assert.match(messageTiers(new ErreurApi('reseau', null), 'fiche'), /injoignable/);
	});

	it('une réponse 2xx illisible est « peut-être faite », jamais une réponse 4xx', () => {
		assert.equal(actionPossiblementFaite(new ErreurApi('reponse_invalide', 200)), true);
		assert.equal(actionPossiblementFaite(new ErreurApi('reponse_invalide', 201)), true);
		assert.equal(actionPossiblementFaite(new ErreurApi('reseau', null)), false);
		assert.equal(actionPossiblementFaite(new ErreurApi('conflit', 409)), false);
	});

	it('les avertissements ne citent aucune valeur et un code inconnu a un message général', () => {
		const types = typesIdentifiantsLegaux(PACK, 'XX');
		assert.match(
			messageAvertissement({ code: 'identifiant_doublon', type: 'TYPE_A', tiers: [U(2)] }, types),
			/Type A/
		);
		for (const code of [
			'courriel_forme',
			'compte_bancaire_doublon',
			'noms_differents',
			'identifiants_differents'
		]) {
			const m = messageAvertissement({ code }, types);
			assert.ok(!m.startsWith('tiers.') && !m.includes('{'), code);
		}
		assert.match(messageAvertissement({ code: 'futur' }, types), /ne sait pas expliquer/);
	});
});

describe('recherche : aucune donnée personnelle hors de la requête à l’API', () => {
	// La recherche est un nom : ni dans l'adresse de l'interface, ni dans un stockage du navigateur,
	// ni dans la console. Contrôle de source des écrans qui la saisissent.
	const sources = ['composants/tiers/ListeTiers.svelte', 'composants/tiers/FusionTiers.svelte'].map(
		(f) => [f, readFileSync(new URL(`./${f}`, import.meta.url), 'utf8')] as const
	);

	it('les écrans de recherche ne naviguent, ne stockent ni ne journalisent', () => {
		for (const [fichier, source] of sources) {
			// Aucun nettoyage par expression régulière : on examine le source à partir de la première
			// balise `<script` (le commentaire d'en-tête, qui explique la règle, la précède).
			const debut = source.indexOf('<script');
			assert.notEqual(debut, -1, fichier);
			const code = source.slice(debut);
			for (const interdit of [
				'goto(',
				'localStorage',
				'sessionStorage',
				'indexedDB',
				'history.',
				'searchParams',
				'console.',
				'document.cookie',
				'replaceState',
				'pushState'
			]) {
				assert.ok(!code.includes(interdit), `${fichier} : ${interdit}`);
			}
		}
	});

	it('ces écrans lisent la liste par le filtre du serveur, jamais par un filtre local', () => {
		for (const [fichier, source] of sources) {
			assert.ok(source.includes('listerPageTiers'), fichier);
			assert.ok(!source.includes('filtrerTiers'), fichier);
		}
	});
});

describe('types de tiers', () => {
	it('le type « autre » garde son libellé pour un tiers existant', () => {
		assert.equal(libelleTypeTiers('autre'), 'Autre');
	});
});

describe('anonymisation : étapes à faire', () => {
	it('aucune étape faite : les deux restent', () => {
		assert.deepEqual(etapesRestantes([]), ['contact', 'complete']);
	});
	it('l’étape contact faite : reste la complète', () => {
		assert.deepEqual(etapesRestantes(['contact']), ['complete']);
	});
	it('l’étape complète comprend la première : plus rien à faire', () => {
		assert.deepEqual(etapesRestantes(['complete']), []);
		assert.deepEqual(etapesRestantes(['contact', 'complete']), []);
	});
});

describe('relecture de la fiche après une action sensible', () => {
	const base = FICHE;
	const efface: FicheTiers = { ...FICHE, identifiants: [], adresses: [], contacts: [] };

	it('un changement hors formulaire (archivage, avertissements) ne touche pas aux saisies', () => {
		const archivee: FicheTiers = {
			...FICHE,
			actif: false,
			motif_archivage: 'x',
			avertissements: []
		};
		assert.equal(formulaireModifie(base, archivee), false);
		const avant = formulaireDepuis(base);
		const courant = formulaireDepuis(base);
		courant.nom = 'Saisie en cours';
		assert.equal(suiteRelecture({ base, nouvelle: archivee, avant, courant }), 'identique');
	});

	it('données effacées et formulaire intact : il est recréé depuis la fiche relue', () => {
		assert.equal(formulaireModifie(base, efface), true);
		const avant = formulaireDepuis(base);
		assert.equal(
			suiteRelecture({ base, nouvelle: efface, avant, courant: formulaireDepuis(base) }),
			'adopter'
		);
	});

	it('données effacées et saisies non enregistrées : saisies gardées, fiche périmée', () => {
		const avant = formulaireDepuis(base);
		const courant = formulaireDepuis(base);
		courant.contacts[0]!.valeur = 'autre@b.example';
		assert.equal(suiteRelecture({ base, nouvelle: efface, avant, courant }), 'perimee');
		// Des blancs seuls ne sont pas une saisie.
		const blancs = formulaireDepuis(base);
		blancs.nom = ` ${blancs.nom} `;
		assert.equal(suiteRelecture({ base, nouvelle: efface, avant, courant: blancs }), 'adopter');
	});

	const ok = (comptes: ComptesBancairesTiers['comptes']): Resultat<ComptesBancairesTiers> => ({
		ok: true,
		valeur: { id: U(1), comptes, avertissements: [] }
	});
	const compte = { id: U(20), type: 'IBAN', numero: 'N-1', etablissement: null, devise: null };

	it('les coordonnées effacées par le serveur font recréer la section ; sinon rien ne change', () => {
		assert.equal(bancairesChanges(ok([compte]), ok([])), true);
		assert.equal(bancairesChanges(ok([compte]), ok([{ ...compte }])), false);
		assert.equal(bancairesChanges(ok([compte]), ok([{ ...compte, numero: 'N-2' }])), true);
		assert.equal(bancairesChanges(null, null), false);
		assert.equal(bancairesChanges(null, ok([])), true);
		const refus = (statut: number): Resultat<ComptesBancairesTiers> => ({
			ok: false,
			erreur: new ErreurApi('interdit', statut)
		});
		assert.equal(bancairesChanges(refus(403), refus(403)), false);
		assert.equal(bancairesChanges(refus(403), refus(404)), true);
		assert.equal(bancairesChanges(ok([]), refus(403)), true);
	});
});
