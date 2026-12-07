<!--
	Analyse (aperçu, rien n'est écrit) puis import des lignes d'un relevé déposé, avec un profil.

	Ordre des opérations : fichier, format (profil) et journal, comme l'assistant d'import de Tryton
	(`account_statement/view/statement_import_start_form.xml:9-19`) ; l'aperçu avant écriture est un choix
	Sigma (l'import est en ajout seul et ne se défait pas).

	Le serveur décide : lecture par le profil, doublons (ignorés et signalés ; un fichier sans ligne nouvelle
	est refusé, 409), soldes (début plus mouvements égale fin ; 422 `releve_soldes_incoherents`),
	avertissements. Les textes du fichier sont affichés comme texte, avec leurs alertes ; rien du fichier
	n'est gardé dans le navigateur.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		analyserDepot,
		importerDepot,
		type Analyse,
		type CorpsImport,
		type DepotReleve,
		type Profil,
		type ResultatImport
	} from '#lib/api/releves.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { chercher } from '#lib/i18n/index.ts';
	import { dateHeure } from '#lib/instants.ts';
	import type { Regional } from '#lib/regional.ts';
	import { lireRangs } from '#lib/releves.ts';
	import { diagnostiquerMontantSigne } from '#lib/releves-montants.ts';
	import { messageAvertissementReleve } from '#lib/tresorerie.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';
	import TexteReleve from './TexteReleve.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		depots: readonly DepotReleve[];
		profils: readonly Profil[];
		regional: Regional;
		/** Dépôt à analyser (le dernier déposé, ou choisi dans la liste). */
		depotChoisi: Uuid | null;
		peutImporter: boolean;
		onimporte: () => void;
	}

	let { cabinet, dossier, depots, profils, regional, depotChoisi, peutImporter, onimporte }: Props =
		$props();

	// svelte-ignore state_referenced_locally
	let depot = $state<string>(depotChoisi ?? depots[0]?.id ?? '');
	// svelte-ignore state_referenced_locally
	let profil = $state<string>(profils[0]?.id ?? '');
	let version = $state('');
	let analyse = $state<Analyse | null>(null);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let resultat = $state<ResultatImport | null>(null);
	let soldeDebut = $state('');
	let soldeFin = $state('');
	let confirmer = $state('');
	let tente = $state(false);
	let zone = $state<HTMLElement>();

	// Un dépôt choisi ailleurs (nouveau dépôt, liste) remplace la sélection et efface l'aperçu.
	$effect(() => {
		if (depotChoisi !== null && depotChoisi !== depot) {
			depot = depotChoisi;
			analyse = null;
			resultat = null;
		}
	});

	const versionLue = $derived(
		/^\d{1,6}$/.test(version.trim()) ? Number.parseInt(version, 10) : undefined
	);
	const lienImport = (id: string) =>
		resolve(`releves/?cabinet=${cabinet}&dossier=${dossier}&import=${id}`);
	const nomDuDepot = (d: DepotReleve) =>
		`${dateHeure(d.depose_le, regional)} — ${d.taille} octets${d.ecartee ? ' (écarté)' : ''}`;

	/** Soldes déclarés : tous deux ou aucun ; chacun signé. */
	const soldes = $derived.by(() => {
		const d = soldeDebut.trim() === '' ? null : diagnostiquerMontantSigne(soldeDebut, regional);
		const f = soldeFin.trim() === '' ? null : diagnostiquerMontantSigne(soldeFin, regional);
		if (d === null && f === null) return { ok: true as const, debut: undefined, fin: undefined };
		if (d === null || f === null || !d.ok || !f.ok) return { ok: false as const };
		return { ok: true as const, debut: d.montant, fin: f.montant };
	});
	const rangs = $derived(lireRangs(confirmer));

	async function analyser(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		erreur = null;
		resultat = null;
		analyse = null;
		if (enCours || depot === '' || profil === '') return;
		enCours = true;
		try {
			analyse = await analyserDepot(api, cabinet, dossier, depot, profil, {
				version: versionLue,
				lignes: 20
			});
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	async function importer(): Promise<void> {
		tente = true;
		erreur = null;
		resultat = null;
		if (enCours || analyse === null || !soldes.ok || rangs === null) return;
		const corps: CorpsImport = {};
		if (soldes.debut !== undefined && soldes.fin !== undefined) {
			corps.solde_debut = soldes.debut;
			corps.solde_fin = soldes.fin;
		}
		if (rangs.length > 0) corps.confirmer = rangs;
		enCours = true;
		try {
			resultat = await importerDepot(api, cabinet, dossier, depot, profil, {
				version: analyse.version,
				corps
			});
			tente = false;
			onimporte();
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}
</script>

<section aria-labelledby="titre-analyse">
	<h2 id="titre-analyse">Analyser et importer</h2>
	{#if depots.length === 0}
		<p>Aucun relevé déposé : déposez d’abord un fichier.</p>
	{:else if profils.length === 0}
		<p>
			Aucun profil d’import dans ce dossier : créez-en un (section « Profils d’import ») pour dire
			comment lire vos fichiers (colonnes, séparateurs, format de date).
		</p>
	{:else}
		<form onsubmit={analyser}>
			<div class="grille-filtre">
				<div class="champ">
					<label for="analyse-depot">Relevé déposé</label>
					<select id="analyse-depot" bind:value={depot}>
						{#each depots as d (d.id)}
							<option value={d.id}>{nomDuDepot(d)}</option>
						{/each}
					</select>
				</div>
				<div class="champ">
					<label for="analyse-profil">Profil d’import</label>
					<select id="analyse-profil" bind:value={profil}>
						{#each profils as p (p.id)}
							<option value={p.id}>{p.nom} (version {p.version})</option>
						{/each}
					</select>
				</div>
				<div class="champ">
					<label for="analyse-version">Version du profil (vide : la dernière)</label>
					<input id="analyse-version" type="text" inputmode="numeric" bind:value={version} />
				</div>
			</div>
			<button type="submit" class="bouton bouton-secondaire" disabled={enCours}>
				Analyser (aperçu)
			</button>
		</form>
	{/if}

	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}
			<MessageMetier
				{erreur}
				contexte={analyse === null && resultat === null && !tente
					? 'L’analyse n’a pas pu être faite.'
					: 'L’import n’a pas été fait.'}
			/>
			{#if erreur.detail?.ligne != null}
				<p class="aide">Ligne {erreur.detail.ligne} du fichier.</p>
			{/if}
			{#if erreur.detail?.motif === 'releve_deja_importe'}
				<p>
					{#if (erreur.detail.lignesDejaImportees ?? 0) > 0}
						{erreur.detail.lignesDejaImportees} ligne(s) déjà importée(s).
					{/if}
					{#each erreur.detail.imports ?? [] as id (id)}
						<a href={lienImport(id)}>Voir l’import précédent</a>&nbsp;
					{/each}
				</p>
			{/if}
		{/if}
		{#if resultat}
			<div class="message message-succes" role="status">
				<p>
					Import n° {resultat.import.rang} enregistré : {resultat.import.lignes_importees} ligne(s) importée(s)
					sur {resultat.import.lignes_lues}, {resultat.import.lignes_ignorees} ignorée(s) (doublons),
					{resultat.import.lignes_confirmees} confirmée(s) comme distinctes. Aucune écriture n’a été créée
					: les lignes sont brutes, en ajout seul.
				</p>
				<p><a href={lienImport(resultat.import.id)}>Voir les lignes de cet import</a></p>
			</div>
			{#each resultat.avertissements as a (`${a.code}:${a.import ?? ''}`)}
				<div class="message message-avertissement" role="status">
					<p>{messageAvertissementReleve(a.code, a.nombre)}</p>
					{#if a.import !== undefined}<p>
							<a href={lienImport(a.import)}>Import précédent</a>
						</p>{/if}
				</div>
			{/each}
			{#if resultat.nombre_alertes > 0}
				<div class="message message-avertissement" role="status">
					<p>
						{resultat.nombre_alertes} alerte(s) sur des textes du fichier (formule, caractère de direction)
						: elles sont visibles sur les lignes.
					</p>
				</div>
			{/if}
			{#if resultat.ignorees.nombre > 0}
				<p class="aide">
					Lignes ignorées (rang dans le fichier) :
					{resultat.ignorees.lignes.map((l) => l.ligne).join(', ')}{resultat.ignorees.nombre >
					resultat.ignorees.lignes.length
						? ', …'
						: ''}. Si l’une d’elles est bien une opération distincte (deux paiements identiques le
					même jour), relancez l’import en indiquant son rang dans « Lignes à confirmer ».
				</p>
			{/if}
		{/if}
	</div>

	{#if analyse}
		<h3>Aperçu</h3>
		<p>
			{analyse.nombre_lignes} ligne(s) lue(s)
			{analyse.premiere_date !== null && analyse.derniere_date !== null
				? `du ${afficherDate(analyse.premiere_date, regional)} au ${afficherDate(analyse.derniere_date, regional)}`
				: ''}
			avec la version {analyse.version} du profil. Statut : {chercher(
				`releve.probant.${analyse.statut_probant}`
			) ?? analyse.statut_probant}.
			{#if analyse.totaux.entrees !== null && analyse.totaux.sorties !== null && analyse.totaux.net !== null}
				Entrées {afficherMontant(analyse.totaux.entrees, regional)}, sorties
				{afficherMontant(analyse.totaux.sorties, regional)}, net {afficherMontant(
					analyse.totaux.net,
					regional
				)}
				({regional.devise}).
			{/if}
			{#if analyse.premier_solde !== null && analyse.dernier_solde !== null}
				Premier solde lu {afficherMontant(analyse.premier_solde, regional)}, dernier
				{afficherMontant(analyse.dernier_solde, regional)}.
			{/if}
		</p>
		{#if analyse.nombre_alertes > 0}
			<div class="message message-avertissement" role="status">
				<p>
					{analyse.nombre_alertes} alerte(s) sur des textes du fichier : formule de tableur ou caractère
					de direction d’écriture. Les textes sont conservés tels quels et jamais exécutés.
				</p>
			</div>
		{/if}
		<div class="defilement" role="region" aria-label="Premières lignes lues">
			<table class="table-edition">
				<caption>
					Premières lignes lues ({analyse.lignes.length} sur {analyse.nombre_lignes})
				</caption>
				<thead>
					<tr>
						<th scope="col">Ligne</th>
						<th scope="col">Date</th>
						<th scope="col">Libellé</th>
						<th scope="col">Référence</th>
						<th scope="col" class="num">Montant</th>
						<th scope="col" class="num">Solde</th>
					</tr>
				</thead>
				<tbody>
					{#each analyse.lignes as l (l.ligne)}
						<tr>
							<td>{l.ligne}</td>
							<td>{afficherDate(l.date, regional)}</td>
							<td><TexteReleve texte={l.libelle} alertes={l.alertes} champ="libelle" /></td>
							<td><TexteReleve texte={l.reference} alertes={l.alertes} champ="reference" /></td>
							<td class="num">{afficherMontant(l.montant, regional)}</td>
							<td class="num">{l.solde === null ? '—' : afficherMontant(l.solde, regional)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>

		{#if peutImporter}
			<h3>Importer</h3>
			<p class="aide">
				L’import écrit les lignes brutes, en ajout seul, sans aucune écriture comptable. Les
				doublons (même compte, date, montant, libellé et référence) sont ignorés et signalés. Soldes
				de début et de fin : à renseigner si le fichier ne les porte pas, ou si le serveur signale
				que le sens du fichier est ambigu (avertissement « soldes ambigus ») : des soldes déclarés
				lèvent l’ambiguïté. Le serveur refuse un fichier dont le solde de début plus les mouvements
				ne donne pas le solde de fin.
			</p>
			<div class="grille-filtre">
				<div class="champ">
					<label for="import-debut">Solde de début déclaré ({regional.devise}, facultatif)</label>
					<input
						id="import-debut"
						type="text"
						inputmode="decimal"
						bind:value={soldeDebut}
						aria-invalid={tente && !soldes.ok ? 'true' : undefined}
						aria-describedby={tente && !soldes.ok ? 'import-erreur-soldes' : undefined}
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="import-fin">Solde de fin déclaré ({regional.devise}, facultatif)</label>
					<input
						id="import-fin"
						type="text"
						inputmode="decimal"
						bind:value={soldeFin}
						aria-invalid={tente && !soldes.ok ? 'true' : undefined}
						aria-describedby={tente && !soldes.ok ? 'import-erreur-soldes' : undefined}
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="import-confirmer">
						Lignes à confirmer comme distinctes (rangs dans le fichier)
					</label>
					<input
						id="import-confirmer"
						type="text"
						bind:value={confirmer}
						autocomplete="off"
						aria-invalid={tente && rangs === null ? 'true' : undefined}
						aria-describedby={tente && rangs === null ? 'import-erreur-rangs' : undefined}
					/>
				</div>
			</div>
			{#if tente && !soldes.ok}
				<div id="import-erreur-soldes" class="message message-erreur" role="alert">
					<p>Déclarez les deux soldes, lisibles dans le format du dossier, ou aucun.</p>
				</div>
			{/if}
			{#if tente && rangs === null}
				<div id="import-erreur-rangs" class="message message-erreur" role="alert">
					<p>
						Les lignes à confirmer sont des rangs entiers séparés par des espaces ou des virgules.
					</p>
				</div>
			{/if}
			<button type="button" class="bouton" disabled={enCours} onclick={importer}>
				Importer les lignes
			</button>
		{/if}
	{/if}
</section>
