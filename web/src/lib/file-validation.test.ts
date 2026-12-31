import assert from 'node:assert/strict';
import { test } from 'node:test';
import type { Proposition } from './api/file-validation.ts';
import { lireUuid, type Uuid } from './api/types.ts';
import {
	actionFile,
	aPlat,
	basculer,
	choisirLot,
	figerLot,
	lotInchange,
	messageLotChange,
	messageSansLot,
	libelleRefusLot,
	propositionsDuLot,
	refusLisibles,
	selectionnable,
	totalDuLot,
	classeNiveau,
	grouperParPiece,
	libelleAlerte,
	libelleMotifIneligibilite,
	libelleMotifDoublon,
	libelleNiveau,
	libelleRaison,
	cibleFocus,
	motifDecisionAdmis,
	peutValider,
	refusDeMotif,
	voisine
} from './file-validation.ts';
import { fr } from './i18n/fr.ts';

const U: Record<string, Uuid> = {};
const id = (nom: string): Uuid => {
	const n = Object.keys(U).length + 1;
	return (U[nom] ??= lireUuid(`00000000-0000-4000-8000-${String(n).padStart(12, '0')}`) as Uuid);
};
const prop = (brouillon: string, piece: string | null): Proposition => ({
	brouillon: id(brouillon),
	version: 1,
	journal: 'AC',
	date: '2026-03-15',
	libelle: brouillon,
	total_debit: '1',
	a_revoir: false,
	niveau: 'eleve',
	raisons: [],
	alertes: [],
	origine_imputation: null,
	piece: piece === null ? null : id(piece),
	etat_piece: null,
	tiers: null,
	doublons_en_attente: 0,
	eligible_lot: true,
	motifs_ineligibilite: []
});

test('regroupement par pièce : ordre de la file, sans pièce à la fin', () => {
	const g = grouperParPiece([prop('a', 'p1'), prop('b', null), prop('c', 'p2'), prop('d', 'p1')]);
	assert.deepEqual(
		g.map((x) => [x.piece, x.propositions.map((p) => p.brouillon)]),
		[
			[id('p1'), [id('a'), id('d')]],
			[id('p2'), [id('c')]],
			[null, [id('b')]]
		]
	);
	assert.deepEqual(
		aPlat(g).map((p) => p.brouillon),
		[id('a'), id('d'), id('c'), id('b')]
	);
});

test('les libellés viennent du catalogue ; un code inconnu est cité comme texte', () => {
	assert.equal(libelleNiveau('eleve'), 'Élevé');
	assert.equal(libelleNiveau(null), 'Non évalué');
	assert.equal(libelleRaison('regle_validee'), fr['fv.raison.regle_validee']);
	assert.match(libelleAlerte('code_futur'), /code_futur/);
	// Même un code de forme hostile (que les gardes refusent) ne devient jamais du balisage évalué.
	assert.equal(libelleAlerte('<b>x</b>').includes('<b>'), true);
	assert.equal(classeNiveau('autre'), 'aucun');
});

test('chaque code que le serveur émet a un libellé', () => {
	const raisons = [
		'controle_bloquant',
		'controles_non_executes',
		'compte_hors_plan',
		'compte_a_creer_signale',
		'classification_illisible',
		'classification_incomplete',
		'champ_illisible',
		'qualite_image_basse',
		'imputation_non_confirmee',
		'tiers_inconnu',
		'alerte_controle',
		'alerte_modele',
		'qualite_image_intermediaire',
		'montant_comparables_insuffisants',
		'montant_anormal',
		'montant_non_verifiable',
		'coordonnees_differentes',
		'coordonnees_inconnues',
		'devise_etrangere',
		'ecart_de_change',
		'immobilisation_probable',
		'avoir_deduit_du_total',
		'regle_validee',
		'imputation_identique_historique'
	];
	for (const r of raisons) assert.ok(`fv.raison.${r}` in fr, r);
	const motifs = [
		'niveau_non_eleve',
		'alertes_presentes',
		'a_revoir',
		'retouche_humaine',
		'proposition_absente',
		'niveau_incoherent',
		'tiers_inutilisable',
		'piece_absente',
		'piece_ecartee',
		'piece_non_proposee',
		'doublon_en_attente',
		'piece_absorbee'
	];
	for (const m of motifs) assert.ok(!libelleMotifIneligibilite(m).includes('non reconnu'), m);
});

const touche = (key: string, plus: Partial<Parameters<typeof actionFile>[0]> = {}) =>
	actionFile({
		key,
		ctrlKey: false,
		metaKey: false,
		altKey: false,
		shiftKey: false,
		surChamp: false,
		...plus
	});

test('raccourcis : navigation, pages, correction ; valider seulement par Ctrl+Entrée', () => {
	assert.equal(touche('j'), 'suivante');
	assert.equal(touche('ArrowDown'), 'suivante');
	assert.equal(touche('k'), 'precedente');
	assert.equal(touche(']'), 'page-suivante');
	assert.equal(touche('['), 'page-precedente');
	assert.equal(touche('c'), 'corriger');
	assert.equal(touche('v'), null);
	assert.equal(touche('Enter'), null);
	assert.equal(touche('Enter', { ctrlKey: true }), 'valider');
	assert.equal(touche('Enter', { ctrlKey: true, shiftKey: true }), null);
});

test('raccourcis : aucune touche ne rejette ni ne retraite (actions explicites, avec motif)', () => {
	const connues = [
		'suivante',
		'precedente',
		'page-suivante',
		'page-precedente',
		'corriger',
		'valider'
	];
	const touches = [
		...'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_=+/\\*.,;:!?',
		'Delete',
		'Backspace',
		'Escape',
		'Enter',
		' '
	];
	for (const key of touches) {
		for (const plus of [
			{},
			{ ctrlKey: true },
			{ shiftKey: true },
			{ ctrlKey: true, shiftKey: true }
		]) {
			const action = touche(key, plus);
			assert.ok(action === null || connues.includes(action), `${key} ${JSON.stringify(plus)}`);
		}
	}
});

test('raccourcis : sans effet dans un champ, avec Alt ou Méta, ou pendant une composition', () => {
	assert.equal(touche('j', { surChamp: true }), null);
	assert.equal(touche('c', { ctrlKey: true }), null);
	assert.equal(touche('j', { altKey: true }), null);
	assert.equal(touche('j', { metaKey: true }), null);
	assert.equal(touche('Enter', { ctrlKey: true, isComposing: true }), null);
	// Une validation définitive ne part jamais d'un champ de saisie (ni le motif d'une décision).
	assert.equal(touche('Enter', { ctrlKey: true, surChamp: true }), null);
});

test('proposition voisine : bornée à la liste', () => {
	const l = [prop('a', null), prop('b', null), prop('c', null)];
	assert.equal(voisine(l, id('a'), -1), 0);
	assert.equal(voisine(l, id('a'), 1), 1);
	assert.equal(voisine(l, id('c'), 1), 2);
	assert.equal(voisine(l, null, 1), 0);
	assert.equal(voisine(l, 'inconnue', -1), 2);
	assert.equal(voisine([], null, 1), -1);
});

test('motif de décision : non vide, sans contrôle, borné en octets', () => {
	assert.equal(motifDecisionAdmis('Même facture'), true);
	assert.equal(motifDecisionAdmis('   '), false);
	assert.equal(motifDecisionAdmis('a\nb'), false);
	assert.equal(motifDecisionAdmis('é'.repeat(500)), true);
	assert.equal(motifDecisionAdmis('é'.repeat(501)), false);
});

test('motif : refuse chaque caractère invisible ou de format que le serveur refuse', () => {
	for (const c of [
		'\u200B',
		'\u202E',
		'\u00AD',
		'\u2028',
		'\u2029',
		'\uFEFF',
		'\u0085',
		'\u2066'
	]) {
		assert.equal(motifDecisionAdmis(`Même${c}facture`), false, c.codePointAt(0)?.toString(16));
	}
	assert.equal(motifDecisionAdmis('Facture n° 1 – règlement é'), true);
});

test('un 400 d’une action à motif est présenté comme un motif refusé', () => {
	assert.equal(refusDeMotif({ statut: 400 }), true);
	assert.equal(refusDeMotif({ statut: 409 }), false);
	// Le dépassement du plafond du lot a son propre message, pas celui d'un motif.
	assert.equal(refusDeMotif({ statut: 400, code: 'lot_trop_grand' }), false);
});

test('raccourcis : aucun ne s’applique pendant la confirmation d’un rejet', () => {
	for (const key of ['j', 'k', 'c', '[', ']', 'ArrowDown', 'ArrowUp']) {
		assert.equal(touche(key, { confirmation: true }), null, key);
	}
	// Ctrl+Entrée, focus sur un bouton de la confirmation : ne valide pas la proposition.
	assert.equal(touche('Enter', { ctrlKey: true, surChamp: false, confirmation: true }), null);
	assert.equal(touche('Enter', { ctrlKey: true, confirmation: false }), 'valider');
	assert.equal(touche('j', { confirmation: false }), 'suivante');
});

test('les refus 409 des rejets et retraitements ont un libellé précis', () => {
	for (const code of [
		'brouillon_perime',
		'proposition_non_rejetable',
		'proposition_deja_rejetee',
		'piece_non_retraitable'
	]) {
		assert.ok(`saisie.motif.${code}` in fr, code);
		assert.equal(fr[`saisie.motif.${code}` as keyof typeof fr].includes('non reconnu'), false);
	}
	assert.match(fr['saisie.motif.piece_non_retraitable'], /analyse est désactivée/);
});

test('les écrans de la file n’injectent jamais de HTML ni ne servent une adresse de stockage', async () => {
	const { readFile } = await import('node:fs/promises');
	const sources = [
		'src/lib/composants/file-validation/FileValidation.svelte',
		'src/lib/composants/file-validation/DetailProposition.svelte',
		'src/lib/composants/file-validation/PieceRejetee.svelte',
		'src/lib/composants/file-validation/BarreLot.svelte',
		'src/lib/composants/file-validation/ResultatLot.svelte',
		'src/routes/(app)/file-validation/+page.svelte'
	];
	for (const chemin of sources) {
		const texte = await readFile(new URL(`../../${chemin}`, import.meta.url), 'utf8');
		assert.equal(
			/\{@html|innerHTML|outerHTML|insertAdjacentHTML|srcdoc/.test(texte),
			false,
			chemin
		);
		assert.equal(/https?:\/\/|blob:|data:/.test(texte), false, chemin);
	}
});

test('une touche maintenue ne valide jamais deux fois ; un nouvel appui valide', () => {
	assert.equal(touche('Enter', { ctrlKey: true, repeat: true }), null);
	assert.equal(touche('Enter', { ctrlKey: true, repeat: false }), 'valider');
	assert.equal(touche('Enter', { ctrlKey: true }), 'valider');
});

test('« Valider » seulement pour administrateur et valideur', () => {
	assert.equal(peutValider('administrateur'), true);
	assert.equal(peutValider('valideur'), true);
	assert.equal(peutValider('collaborateur'), false);
	assert.equal(peutValider('auditeur'), false);
	assert.equal(peutValider('client'), false);
});

test('le focus revient à la proposition voisine, sinon à la liste, jamais nulle part', () => {
	const l = [prop('a', null), prop('b', null)];
	assert.equal(cibleFocus(l, 0), `proposition-${id('a')}`);
	assert.equal(cibleFocus(l, 5), `proposition-${id('b')}`);
	assert.equal(cibleFocus(l, -1), `proposition-${id('a')}`);
	assert.equal(cibleFocus([], 0), 'liste-propositions');
});

test('chaque motif de doublon émis par le serveur a un libellé', async () => {
	const { readFile } = await import('node:fs/promises');
	const lire = (chemin: string) => readFile(new URL(`../../../${chemin}`, import.meta.url), 'utf8');
	// Sources de vérité : les codes écrits dans `doublon_piece.motif` (couches 2 à 4).
	const [doublon, avis, migration] = await Promise.all([
		lire('crates/api/src/doublon.rs'),
		lire('crates/api/src/avis.rs'),
		lire('crates/api/migrations/0630_doublon_piece.sql')
	]);
	const codes = new Set<string>([
		...[...doublon.matchAll(/"((?:logique|recu)_[a-z_]+)"/g)].map((m) => m[1]),
		...[...avis.matchAll(/=> "(avis_[a-z_]+)"/g)].map((m) => m[1]),
		...[...migration.matchAll(/`(logique_[a-z]+)`/g)].map((m) => m[1])
	]);
	for (const attendu of [
		'logique_probable',
		'logique_possible',
		'recu_facture_achat',
		'avis_reference',
		'avis_montant_date'
	]) {
		assert.ok(codes.has(attendu), `la source ne cite plus ${attendu}`);
	}
	for (const code of codes) {
		assert.ok(`fv.doublon.motif.${code}` in fr, `libellé manquant : ${code}`);
		assert.equal(libelleMotifDoublon(code).includes('non reconnu'), false, code);
	}
});

test('les refus 409 des décisions de doublon ont un message', () => {
	for (const code of [
		'doublon_deja_decide',
		'piece_deja_absorbee',
		'doublon_fusion_sans_effet',
		'piece_en_quarantaine'
	]) {
		assert.ok(`saisie.motif.${code}` in fr, code);
	}
});

const avec = (nom: string, plus: Partial<Proposition>): Proposition => ({
	...prop(nom, null),
	...plus
});

test('lot : seules les propositions « élevé » éligibles sont sélectionnables', () => {
	assert.equal(selectionnable(prop('a', null)), true);
	assert.equal(selectionnable(avec('b', { niveau: 'moyen' })), false);
	assert.equal(selectionnable(avec('c', { niveau: 'faible' })), false);
	assert.equal(selectionnable(avec('d', { niveau: null })), false);
	assert.equal(selectionnable(avec('e', { eligible_lot: false })), false);
});

test('lot : « tout sélectionner » est borné au plafond de l’API, jamais à une valeur fixe', () => {
	const liste = [
		prop('a', null),
		avec('m', { niveau: 'moyen' }),
		prop('b', null),
		prop('c', null),
		avec('x', { eligible_lot: false })
	];
	assert.deepEqual(choisirLot(liste, 50), { ids: [id('a'), id('b'), id('c')], laissees: 0 });
	assert.deepEqual(choisirLot(liste, 2), { ids: [id('a'), id('b')], laissees: 1 });
	assert.deepEqual(choisirLot(liste, 1), { ids: [id('a')], laissees: 2 });
	assert.deepEqual(choisirLot(liste, 0), { ids: [], laissees: 3 });
	// Aucun autre niveau, quelle que soit la limite.
	assert.equal(choisirLot(liste, 100).ids.includes(id('m')), false);
});

test('lot : la bascule respecte le plafond et refuse un autre niveau', () => {
	const a = prop('a', null);
	const b = prop('b', null);
	const m = avec('m', { niveau: 'moyen' });
	assert.deepEqual(basculer([], a, 2), [id('a')]);
	assert.deepEqual(basculer([id('a')], a, 2), []);
	assert.deepEqual(basculer([id('a')], b, 2), [id('a'), id('b')]);
	assert.deepEqual(basculer([id('a'), id('b')], prop('c', null), 2), [id('a'), id('b')]);
	assert.deepEqual(basculer([], m, 2), []);
	// On peut toujours désélectionner, même au plafond.
	assert.deepEqual(basculer([id('a'), id('b')], b, 2), [id('a')]);
});

test('lot : ce qui part est la sélection encore présente et éligible', () => {
	const liste = [prop('a', null), avec('b', { eligible_lot: false }), prop('c', null)];
	const sel = [id('a'), id('b'), id('absent')];
	assert.deepEqual(
		propositionsDuLot(liste, sel).map((p) => p.brouillon),
		[id('a')]
	);
});

test('lot : nombre et montant exacts, un total par devise, jamais d’approximation', () => {
	const liste = [
		avec('a', { total_debit: '0.1' }),
		avec('b', { total_debit: '0.2' }),
		avec('c', { total_debit: '1000000000000.000001' })
	];
	assert.deepEqual(totalDuLot(liste, 'ZZD'), {
		nombre: 3,
		montants: [{ devise: 'ZZD', total: '1000000000000.300001' }]
	});
	assert.deepEqual(totalDuLot([], 'ZZD'), { nombre: 0, montants: [] });
	// Un montant illisible n'est jamais ignoré : le total ne serait pas fiable.
	assert.equal(totalDuLot([prop('a', null), avec('x', { total_debit: 'abc' })], 'ZZD'), null);
	assert.equal(totalDuLot([avec('x', { total_debit: '1e3' })], 'ZZD'), null);
});

/** Source Rust du dépôt (les tests s'y réfèrent : les codes de la route ne sont jamais recopiés à la main). */
async function sourceRust(chemin: string): Promise<string> {
	const { readFile } = await import('node:fs/promises');
	return readFile(new URL(`../../../crates/api/src/${chemin}`, import.meta.url), 'utf8');
}

/** Codes (`Self::Variante => "code"`) du bloc `impl <Enum>` de `erreur.rs`, par nom de variante. */
function codesDe(erreur: string, nom: string): Map<string, string> {
	const debut = erreur.indexOf(`impl ${nom} {`);
	assert.ok(debut >= 0, `impl ${nom} absent`);
	const bloc = erreur.slice(debut, erreur.indexOf('\n}\n', debut));
	const codes = new Map<string, string>();
	for (const m of bloc.matchAll(/Self::(\w+)\s*=>\s*"([a-z0-9_]+)"/g)) codes.set(m[1], m[2]);
	assert.ok(codes.size > 5, `codes de ${nom} non trouvés`);
	return codes;
}

test('lot : chaque code de refus de la route a un libellé (codes lus dans la source Rust)', async () => {
	const erreur = await sourceRust('serveur/erreur.rs');
	const conflit = codesDe(erreur, 'MotifConflit');
	const validation = codesDe(erreur, 'MotifValidation');
	const codes = new Set<string>();
	const lusDe = async (chemin: string) => {
		const texte = await sourceRust(chemin);
		for (const m of texte.matchAll(/MotifConflit::(\w+)/g)) {
			const code = conflit.get(m[1]);
			assert.ok(code, `${chemin} : MotifConflit::${m[1]} sans code`);
			codes.add(code);
		}
		for (const m of texte.matchAll(/MotifValidation::(\w+)/g)) {
			const code = validation.get(m[1]);
			assert.ok(code, `${chemin} : MotifValidation::${m[1]} sans code`);
			codes.add(code);
		}
		return texte;
	};
	// La route (`lot_eleves.rs`), le chemin commun du lot (`lot.rs`) et la validation unitaire
	// (`validation.rs`) qu'il rejoue : tous les motifs qu'ils peuvent citer dans un refus.
	const eleves = await lusDe('serveur/routes/brouillard/lot_eleves.rs');
	const lot = await lusDe('serveur/routes/brouillard/lot.rs');
	await lusDe('serveur/routes/brouillard/validation.rs');
	// Codes écrits en clair : identifiant absent (`brouillon_absent`) et brouillon sans proposition
	// (`origine_non_ia`).
	for (const m of (eleves + lot).matchAll(/code:\s*"([a-z0-9_]+)"|vec!\["([a-z0-9_]+)"\]/g)) {
		codes.add(m[1] ?? m[2]);
	}
	// Éligibilité (`base/file_validation.rs::motifs_ineligibilite`) : chaque littéral du corps de la fonction.
	const faits = await sourceRust('base/file_validation.rs');
	const debut = faits.indexOf('pub fn motifs_ineligibilite');
	assert.ok(debut >= 0, 'motifs_ineligibilite absent');
	const corps = faits.slice(debut, faits.indexOf('\n}\n', debut));
	// Seuls les littéraux **poussés** comme motifs (pas `Some("eleve")`, une comparaison).
	for (const m of corps.matchAll(/motifs\.push\("([a-z0-9_]+)"\)/g)) codes.add(m[1]);
	for (const attendu of [
		'brouillon_perime',
		'brouillon_absent',
		'origine_non_ia',
		'niveau_non_eleve'
	]) {
		assert.ok(codes.has(attendu), `la source ne cite plus ${attendu}`);
	}
	assert.ok(codes.size > 25, `trop peu de codes lus : ${codes.size}`);
	for (const code of codes) {
		assert.equal(
			libelleRefusLot(code).includes('non reconnu'),
			false,
			`libellé manquant : ${code}`
		);
	}
});

test('lot : lot_trop_grand a un message, un 400 de motif n’est pas confondu avec lui', () => {
	assert.ok('erreur.lot_trop_grand' in fr);
});

test('lot refusé : les refus sont regroupés par proposition, libellés par l’interface', () => {
	const liste = [prop('a', null), prop('b', null)];
	const lisibles = refusLisibles(liste, [
		{ ecriture: id('a'), code: 'niveau_non_eleve' },
		{ ecriture: id('a'), code: 'alertes_presentes' },
		{ ecriture: id('inconnue'), code: 'brouillon_absent' },
		{ ecriture: id('b'), code: 'code_futur' }
	]);
	assert.equal(lisibles.length, 3);
	assert.equal(lisibles[0].libelle, 'a');
	assert.equal(lisibles[0].motifs.length, 2);
	assert.equal(lisibles[1].libelle, null);
	assert.match(lisibles[2].motifs[0], /non reconnu/);
});

test('lot figé : copie du lot affiché, nombre et montants, jamais un lot partiel', () => {
	const liste = [avec('a', { total_debit: '10.5', version: 3 }), avec('b', { total_debit: '4' })];
	const r = figerLot(liste, 'ZZD', 50);
	assert.ok('lot' in r);
	if ('lot' in r) {
		assert.deepEqual(r.lot.elements, [
			{ brouillon: id('a'), version: 3 },
			{ brouillon: id('b'), version: 1 }
		]);
		assert.equal(r.lot.nombre, 2);
		assert.deepEqual(r.lot.total.montants, [{ devise: 'ZZD', total: '14.5' }]);
		// Modifier la liste ensuite ne change pas la copie figée.
		liste[0].version = 99;
		liste.pop();
		assert.equal(r.lot.elements[0].version, 3);
		assert.equal(r.lot.nombre, 2);
		assert.equal(Object.isFrozen(r.lot), true);
	}
	assert.deepEqual(figerLot([], 'ZZD', 50), { raison: 'vide' });
	assert.deepEqual(figerLot([prop('a', null), prop('b', null)], 'ZZD', 1), {
		raison: 'trop_grand'
	});
	assert.deepEqual(figerLot([avec('x', { total_debit: 'abc' })], 'ZZD', 50), {
		raison: 'montant_illisible'
	});
	assert.deepEqual(figerLot([avec('x', { brouillon: 'pas-un-uuid' as Uuid })], 'ZZD', 50), {
		raison: 'identifiant_illisible'
	});
	for (const raison of [
		'vide',
		'trop_grand',
		'montant_illisible',
		'identifiant_illisible'
	] as const) {
		assert.notEqual(messageSansLot(raison), '');
		assert.equal(messageSansLot(raison).includes('fv.lot'), false);
	}
});

test('lot figé : la confirmation n’est plus valable dès que le lot, une version ou le plafond change', () => {
	const liste = [prop('a', null), prop('b', null)];
	const r = figerLot(liste, 'ZZD', 50);
	assert.ok('lot' in r);
	if (!('lot' in r)) return;
	assert.equal(lotInchange(r.lot, liste, 50), true);
	// Une proposition retirée ou ajoutée.
	assert.equal(lotInchange(r.lot, [liste[0]], 50), false);
	assert.equal(lotInchange(r.lot, [...liste, prop('c', null)], 50), false);
	// Autre ordre, autre version.
	assert.equal(lotInchange(r.lot, [liste[1], liste[0]], 50), false);
	assert.equal(lotInchange(r.lot, [liste[0], avec('b', { version: 2 })], 50), false);
	// Plafond abaissé sous le lot.
	assert.equal(lotInchange(r.lot, liste, 1), false);
	assert.match(messageLotChange(), /rien n’a été validé/);
});
