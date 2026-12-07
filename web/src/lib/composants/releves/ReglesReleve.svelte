<!--
	Règles de suggestion et compte d'attente.

	Règles ORDONNÉES du dossier : la première qui correspond l'emporte (Tryton
	`account_statement_rule/account.py:46-57`, `break` à la première ; OCA `account_reconcile_oca` trie par
	`sequence`, `models/account_reconcile_model.py:185`). Critères : compte de trésorerie, sens, montant signé
	(min, max), libellé (contient, ne contient pas, expression régulière linéaire et bornée). Effet : une
	PROPOSITION de brouillon (compte, tiers, libellé), jamais une écriture ; aucune formule évaluée (le
	`simple_eval` de Tryton n'est pas repris). Versionnées en ajout seul : désactiver publie une version
	inactive. Le serveur valide la règle et refuse l'expression trop grosse (`releve_regle_motif`).

	Compte d'attente : désignation obligatoire avant la première proposition sans règle (Odoo
	`account_journal.py:508-518`, Tryton `statement.py:596-614`) ; l'interface n'en suggère aucun numéro
	elle-même : elle affiche les suggestions que le serveur tire des données du plan, à confirmer.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import type { Compte, Tiers } from '#lib/api/referentiel.ts';
	import type { Resultat } from '#lib/api/resultat.ts';
	import {
		creerRegle,
		designerCompteAttente,
		listerRegles,
		MODES_LIBELLE,
		versionnerRegle,
		type CompteAttente,
		type RegleReleve
	} from '#lib/api/releves.ts';
	import type { CompteTresorerie } from '#lib/api/tresorerie.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { versSaisie } from '#lib/montants.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import type { Regional } from '#lib/regional.ts';
	import {
		regleDepuisSaisie,
		SAISIE_REGLE_VIDE,
		type ProblemeRegle,
		type SaisieRegle
	} from '#lib/releves.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regles: readonly RegleReleve[];
		/** Curseur de la page suivante ; `null` : la liste est complète. */
		suivant: string | null;
		compteAttente: Resultat<CompteAttente>;
		comptes: readonly CompteTresorerie[];
		plan: readonly Compte[];
		tiers: readonly Tiers[];
		regional: Regional;
		peutParametrer: boolean;
		onmaj: () => void;
	}

	let {
		cabinet,
		dossier,
		regles,
		suivant,
		compteAttente,
		comptes,
		plan,
		tiers,
		regional,
		peutParametrer,
		onmaj
	}: Props = $props();

	// svelte-ignore state_referenced_locally
	let lues = $state<RegleReleve[]>([...regles]);
	// svelte-ignore state_referenced_locally
	let curseur = $state<string | null>(suivant);

	// La page relit la liste après un changement : l'état copié suit les nouvelles données.
	$effect(() => {
		lues = [...regles];
		curseur = suivant;
	});

	async function suite(): Promise<void> {
		if (curseur === null || enCours) return;
		enCours = true;
		erreur = null;
		try {
			const p = await listerRegles(api, cabinet, dossier, curseur);
			const vues = new Set(lues.map((r) => r.id));
			lues = [...lues, ...p.regles.filter((r) => !vues.has(r.id))];
			curseur = p.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	const LIBELLES_MODE = {
		contient: 'Contient',
		ne_contient_pas: 'Ne contient pas',
		expression: 'Expression régulière (casse respectée)'
	} as const;
	const PROBLEMES: Record<ProblemeRegle, string> = {
		nom_vide: 'Le nom de la règle est obligatoire.',
		rang: 'Le rang est un entier (ordre d’application, 1 en premier).',
		compte_vide: 'Le compte de contrepartie est obligatoire.',
		montant_min: 'Le montant minimal n’est pas lisible.',
		montant_max: 'Le montant maximal n’est pas lisible.',
		libelle_vide: 'Indiquez le texte à chercher dans le libellé.'
	};

	let saisie = $state<SaisieRegle>({ ...SAISIE_REGLE_VIDE });
	let versionDe = $state<RegleReleve | null>(null);
	let tente = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let fait = $state<string | null>(null);
	let attente = $state('');
	let zone = $state<HTMLElement>();

	const diagnostic = $derived(regleDepuisSaisie(saisie, regional));
	const candidats = $derived(plan.filter((c) => c.actif && c.mouvement && c.collectif !== true));
	const nomCompte = (id: string | null | undefined) =>
		id == null ? 'tous' : (comptes.find((c) => c.id === id)?.nom ?? '—');

	function resume(r: RegleReleve): string {
		const d = r.regle;
		const morceaux: string[] = [];
		if (d.sens) morceaux.push(d.sens === 'entree' ? 'entrées' : 'sorties');
		if (d.montant_min != null) morceaux.push(`≥ ${afficherMontant(d.montant_min, regional)}`);
		if (d.montant_max != null) morceaux.push(`≤ ${afficherMontant(d.montant_max, regional)}`);
		if (d.libelle)
			morceaux.push(`${LIBELLES_MODE[d.libelle.mode].toLowerCase()} « ${d.libelle.valeur} »`);
		return morceaux.length === 0 ? 'toute ligne' : morceaux.join(', ');
	}

	function nouvelleVersion(r: RegleReleve): void {
		versionDe = r;
		const d = r.regle;
		saisie = {
			nom: r.nom,
			rang: String(r.rang),
			actif: r.actif,
			compteTresorerie: d.compte_tresorerie ?? '',
			sens: d.sens ?? '',
			montantMin: d.montant_min == null ? '' : versSaisie(d.montant_min, regional),
			montantMax: d.montant_max == null ? '' : versSaisie(d.montant_max, regional),
			modeLibelle: d.libelle?.mode ?? '',
			valeurLibelle: d.libelle?.valeur ?? '',
			compte: d.effet.compte,
			tiers: d.effet.tiers ?? '',
			libelle: d.effet.libelle ?? ''
		};
		fait = null;
		erreur = null;
	}
	function annuler(): void {
		versionDe = null;
		saisie = { ...SAISIE_REGLE_VIDE };
		tente = false;
	}

	async function lancer(travail: () => Promise<string>): Promise<void> {
		erreur = null;
		fait = null;
		if (enCours) return;
		enCours = true;
		try {
			fait = await travail();
			onmaj();
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	async function publier(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		tente = true;
		if (!diagnostic.ok) return;
		const { nom, rang, actif, regle } = diagnostic;
		await lancer(async () => {
			const corps = { nom, rang, actif, regle };
			const rendue =
				versionDe === null
					? await creerRegle(api, cabinet, dossier, corps)
					: await versionnerRegle(api, cabinet, dossier, versionDe.id, corps);
			annuler();
			return `Règle « ${rendue.nom} » enregistrée : version ${rendue.version}.`;
		});
	}

	async function designer(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		if (attente.trim() === '') return;
		await lancer(async () => {
			const rendu = await designerCompteAttente(api, cabinet, dossier, attente);
			attente = '';
			return `Compte d’attente désigné : ${rendu.designe?.compte ?? ''} (version ${rendu.designe?.version ?? ''}).`;
		});
	}
</script>

<section aria-labelledby="titre-regles">
	<h2 id="titre-regles">Règles de suggestion et compte d’attente</h2>
	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}<MessageMetier {erreur} contexte="L’enregistrement n’a pas été fait." />{/if}
		{#if fait}<div class="message message-succes" role="status"><p>{fait}</p></div>{/if}
	</div>

	<h3>Compte d’attente</h3>
	{#if !compteAttente.ok}
		<MessageErreur
			erreur={compteAttente.erreur}
			contexte="Le compte d’attente n’a pas pu être lu."
		/>
	{:else}
		{@const ca = compteAttente.valeur}
		{#if ca.designe === null}
			<div class="message message-avertissement" role="status">
				<p>
					Aucun compte d’attente n’est désigné : une ligne sans règle ne peut pas recevoir de
					brouillon (statut « à justifier »). À confirmer par l’expert-comptable.
				</p>
			</div>
		{:else}
			<p>
				Compte d’attente : <span class="mono">{ca.designe.compte}</span> (version {ca.designe
					.version}). Il est soldé à la clôture.
			</p>
		{/if}
		{#if ca.suggestions.length > 0}
			<p class="aide">
				Suggestions des données du plan (à confirmer, jamais appliquées d’office) :
				{#each ca.suggestions as s (s.numero)}
					<span class="mono">{s.numero}</span> <bdi>{s.intitule}</bdi> ({s.source})&nbsp;
				{/each}
			</p>
		{/if}
		{#if peutParametrer}
			<form onsubmit={designer} novalidate>
				<div class="champ">
					<label for="attente-compte">Désigner le compte d’attente</label>
					<select id="attente-compte" bind:value={attente}>
						<option value="">— Choisir un compte —</option>
						{#each candidats as c (c.id)}
							<option value={c.numero}>{c.numero} — {c.intitule}</option>
						{/each}
					</select>
					<span class="aide">
						Un compte de mouvement actif, ni collectif ni de trésorerie : le serveur contrôle.
					</span>
				</div>
				<button type="submit" class="bouton bouton-secondaire" disabled={enCours || attente === ''}>
					Désigner
				</button>
			</form>
		{/if}
	{/if}

	<h3>Règles (ordre d’application)</h3>
	{#if lues.length === 0}
		<p>Aucune règle : toutes les lignes iront sur le compte d’attente.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Règles de suggestion">
			<table class="table-edition">
				<caption>Règles de suggestion : la première qui correspond l’emporte</caption>
				<thead>
					<tr>
						<th scope="col">Rang</th>
						<th scope="col">Nom</th>
						<th scope="col">Compte de trésorerie</th>
						<th scope="col">Critères</th>
						<th scope="col">Contrepartie</th>
						<th scope="col">État</th>
						<th scope="col"><span class="sr-only">Actions</span></th>
					</tr>
				</thead>
				<tbody>
					{#each lues as r (r.id)}
						<tr>
							<td>{r.rang}</td>
							<th scope="row"><bdi>{r.nom}</bdi> (v{r.version})</th>
							<td><bdi>{nomCompte(r.regle.compte_tresorerie)}</bdi></td>
							<td><bdi>{resume(r)}</bdi></td>
							<td class="mono">{r.regle.effet.compte}</td>
							<td>{r.actif ? 'Active' : 'Inactive'}</td>
							<td>
								{#if peutParametrer}
									<button
										type="button"
										class="bouton bouton-secondaire"
										onclick={() => nouvelleVersion(r)}
									>
										Nouvelle version
									</button>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}

	{#if curseur !== null}
		<p class="aide">{traduire('releve.suite_tronquee')}</p>
		<p>
			<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={suite}>
				Charger la suite des règles
			</button>
		</p>
	{/if}

	{#if peutParametrer}
		<h3>{versionDe === null ? 'Créer une règle' : `Nouvelle version de « ${versionDe.nom} »`}</h3>
		<form onsubmit={publier} novalidate>
			<div class="grille-filtre">
				<div class="champ">
					<label for="regle-nom">Nom</label>
					<input
						id="regle-nom"
						type="text"
						bind:value={saisie.nom}
						maxlength="200"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="regle-rang">Rang d’application</label>
					<input id="regle-rang" type="text" inputmode="numeric" bind:value={saisie.rang} />
				</div>
				<div class="champ">
					<label for="regle-treso">Compte de trésorerie</label>
					<select id="regle-treso" bind:value={saisie.compteTresorerie}>
						<option value="">Tous</option>
						{#each comptes as c (c.id)}<option value={c.id}>{c.nom}</option>{/each}
					</select>
				</div>
				<div class="champ">
					<label for="regle-sens">Sens</label>
					<select id="regle-sens" bind:value={saisie.sens}>
						<option value="">Tous</option>
						<option value="entree">Entrées (montant positif)</option>
						<option value="sortie">Sorties (montant négatif)</option>
					</select>
				</div>
				<div class="champ">
					<label for="regle-min">Montant minimal signé ({regional.devise})</label>
					<input
						id="regle-min"
						type="text"
						inputmode="decimal"
						bind:value={saisie.montantMin}
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="regle-max">Montant maximal signé ({regional.devise})</label>
					<input
						id="regle-max"
						type="text"
						inputmode="decimal"
						bind:value={saisie.montantMax}
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="regle-mode">Libellé ou référence</label>
					<select id="regle-mode" bind:value={saisie.modeLibelle}>
						<option value="">Sans critère</option>
						{#each MODES_LIBELLE as m (m)}<option value={m}>{LIBELLES_MODE[m]}</option>{/each}
					</select>
				</div>
				<div class="champ">
					<label for="regle-valeur">Texte ou expression</label>
					<input
						id="regle-valeur"
						type="text"
						bind:value={saisie.valeurLibelle}
						maxlength="200"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="regle-compte">Compte de contrepartie</label>
					<select id="regle-compte" bind:value={saisie.compte}>
						<option value="">— Choisir un compte —</option>
						{#each candidats as c (c.id)}<option value={c.numero}>
								{c.numero} — {c.intitule}
							</option>{/each}
					</select>
				</div>
				<div class="champ">
					<label for="regle-tiers">Tiers (facultatif)</label>
					<select id="regle-tiers" bind:value={saisie.tiers}>
						<option value="">Aucun</option>
						{#each tiers as t (t.id)}<option value={t.id}>{t.nom}</option>{/each}
					</select>
				</div>
				<div class="champ">
					<label for="regle-libelle">Libellé du brouillon (facultatif)</label>
					<input
						id="regle-libelle"
						type="text"
						bind:value={saisie.libelle}
						maxlength="200"
						autocomplete="off"
					/>
				</div>
			</div>
			<label class="choix-bom">
				<input type="checkbox" bind:checked={saisie.actif} />
				Règle active
			</label>
			<p class="aide">{traduire('releve.regle.aide')}</p>
			{#if tente && !diagnostic.ok}
				<ul class="message message-erreur" role="alert">
					{#each diagnostic.problemes as p (p)}<li>{PROBLEMES[p]}</li>{/each}
				</ul>
			{/if}
			<div class="barre-actions">
				<button type="submit" class="bouton" disabled={enCours}>
					{versionDe === null ? 'Créer la règle' : 'Publier la version'}
				</button>
				{#if versionDe !== null}
					<button type="button" class="bouton bouton-secondaire" onclick={annuler}>Annuler</button>
				{/if}
			</div>
		</form>
	{/if}
</section>
